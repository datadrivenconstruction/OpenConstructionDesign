// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::collections::HashMap;

use ddc_geom::arc::BulgeRing;
use ddc_geom::{v2, v3, V2, V3};
use ddc_model::{Form, LayerSpec, MassSpec, Model, SolidForm, SolidFrame, SolidSection, SolidSpec, WallSpec};

use super::merge_planar;
use crate::ifc::{export_ifc_with, plan_bytes, validate_ifc, IfcOptions, IfcSchema, PMesh};

const STAMP: &str = "2026-01-01T00:00:00";

fn opts(schema: IfcSchema) -> IfcOptions {
    IfcOptions {
        schema,
        timestamp: Some(STAMP.into()),
        ..Default::default()
    }
}

fn count(t: &str, e: &str) -> usize {
    t.matches(&format!("={e}(")).count()
}

fn poly(pts: &[(f64, f64)]) -> BulgeRing {
    BulgeRing {
        pts: pts.iter().map(|p| v2(p.0, p.1)).collect(),
        bulges: vec![0.0; pts.len()],
    }
}

fn circle(c: V2, r: f64) -> BulgeRing {
    BulgeRing {
        pts: vec![c + v2(r, 0.0), c + v2(-r, 0.0)],
        bulges: vec![1.0, 1.0],
    }
}

fn solid(m: &mut Model, l: i64, form: SolidForm) -> i64 {
    m.add_solid(&SolidSpec {
        level: l,
        name: String::new(),
        void: false,
        material: "concrete".into(),
        frame: SolidFrame::default(),
        form,
        ifc: None,
    })
    .unwrap()
}

fn volume(p: &PMesh) -> f64 {
    let v = |i: u32| {
        let q = p.positions[i as usize];
        v3(q[0], q[1], q[2])
    };
    p.indices
        .chunks(3)
        .map(|t| v(t[0]).dot(v(t[1]).cross(v(t[2]))))
        .sum::<f64>()
        .abs()
        / 6.0
}

fn bbox(pts: impl Iterator<Item = V3>) -> (V3, V3) {
    let big = f64::INFINITY;
    pts.fold((v3(big, big, big), v3(-big, -big, -big)), |(lo, hi), p| {
        (
            v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
            v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
        )
    })
}

fn pbox(p: &PMesh) -> (V3, V3) {
    bbox(p.positions.iter().map(|q| v3(q[0], q[1], q[2])))
}

/// Each written body read back by the own importer: volume within 1 %, bounding box within
/// `tol`; matched by volume. The own file comes back as exact solid rows; the geometry is read
/// as another program would, with the editor's property set renamed away.
fn read_back(m: &Model, ids: &[i64], t: &str, tol: f64) {
    let own = plan_bytes(t.as_bytes()).unwrap();
    assert_eq!(own.solids.len(), ids.len(), "{:?}", own.report.warnings);
    let foreign = t.replace("'DDC_GenericSolid'", "'Foreign_Solid'");
    let plan = plan_bytes(foreign.as_bytes()).unwrap();
    assert_eq!(plan.meshes.len(), ids.len(), "{:?}", plan.report.skipped);
    for id in ids {
        let want = m.solid_quantities(*id).unwrap().unwrap().volume;
        let mesh = m.solid_mesh(*id).unwrap();
        let (lo, hi) = bbox(mesh.positions.iter().copied());
        let got = plan
            .meshes
            .iter()
            .min_by(|a, b| (volume(a) - want).abs().total_cmp(&(volume(b) - want).abs()))
            .unwrap();
        let v = volume(got);
        assert!((v - want).abs() < 0.01 * want, "solid {id}: {v} vs {want}");
        let (glo, ghi) = pbox(got);
        assert!((glo - lo).len() < tol && (ghi - hi).len() < tol, "solid {id}: bbox");
    }
}

fn blend_model() -> (Model, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let sq = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
    // top: half the bottom, shifted, listed from another vertex
    let top = [(1.5, 0.5), (1.5, 1.5), (0.5, 1.5), (0.5, 0.5)];
    let a = solid(
        &mut m,
        l,
        SolidForm::Blend {
            bottom: poly(&sq),
            top: poly(&top),
            height: 3.0,
        },
    );
    let b = solid(
        &mut m,
        l,
        SolidForm::Blend {
            bottom: circle(v2(6.0, 0.0), 1.0),
            top: circle(v2(6.3, 0.1), 0.6),
            height: 2.0,
        },
    );
    // square to circle: no taper, triangles
    let c = solid(
        &mut m,
        l,
        SolidForm::Blend {
            bottom: poly(&[(10.0, 0.0), (12.0, 0.0), (12.0, 2.0), (10.0, 2.0)]),
            top: circle(v2(11.0, 1.0), 0.8),
            height: 2.0,
        },
    );
    let d = solid(
        &mut m,
        l,
        SolidForm::Revolve {
            profile: SolidSection::polygon(vec![
                v2(1.0, 0.0),
                v2(2.0, 0.0),
                v2(2.0, 1.0),
                v2(1.0, 1.0),
            ]),
            axis_o: v2(0.0, 0.0),
            axis_d: v2(0.0, 1.0),
            start: 0.5,
            end: 2.0,
        },
    );
    (m, vec![a, b, c, d])
}

#[test]
fn similar_blends_are_tapered_extrusions_and_read_back() {
    let (m, ids) = blend_model();
    let (t, w) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    assert_eq!(count(&t, "IFCEXTRUDEDAREASOLIDTAPERED"), 2, "square and circle pairs");
    assert_eq!(count(&t, "IFCDERIVEDPROFILEDEF"), 2);
    assert_eq!(count(&t, "IFCREVOLVEDAREASOLID"), 1, "the revolve with a start angle");
    let tess = |t: &str| count(t, "IFCTRIANGULATEDFACESET") + count(t, "IFCPOLYGONALFACESET");
    assert_eq!(tess(&t), 1, "square to circle");
    assert!(t.contains("'AdvancedSweptSolid'"));
    assert!(w.iter().all(|x| !x.contains("triangles")), "{w:?}");
    let rep = validate_ifc(t.as_bytes());
    assert!(rep.is_clean(), "{:?}", rep.errors);
    read_back(&m, &ids, &t, 0.02);
}

#[test]
fn tessellated_option_and_ifc2x3_flatten_with_a_note() {
    let (m, ids) = blend_model();
    let flat = IfcOptions {
        tessellate: true,
        ..opts(IfcSchema::Ifc4)
    };
    let (t, w) = export_ifc_with(&m, &flat).unwrap();
    assert_eq!(count(&t, "IFCEXTRUDEDAREASOLIDTAPERED"), 0);
    let tess = count(&t, "IFCTRIANGULATEDFACESET") + count(&t, "IFCPOLYGONALFACESET");
    assert_eq!(tess, 3);
    assert!(
        w.iter().any(|x| x.starts_with("2 typed solids written as triangles: exact")),
        "{w:?}"
    );
    assert!(validate_ifc(t.as_bytes()).is_clean());
    read_back(&m, &ids, &t, 0.02);
    let (t2, w2) = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap();
    assert!(!t2.contains("TAPERED") && !t2.contains("IFCTRIANGULATEDFACESET"));
    assert!(t2.contains("IFCFACETEDBREP"));
    assert!(w2.iter().any(|x| x.contains("IFC2X3 has no exact form")), "{w2:?}");
    let rep = validate_ifc(t2.as_bytes());
    assert!(rep.is_clean(), "{:?}", rep.errors);
    // the option does not leak into the next export
    let (t3, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    assert_eq!(count(&t3, "IFCEXTRUDEDAREASOLIDTAPERED"), 2);
}

#[test]
fn validator_rejects_a_taper_without_derived_end_and_a_short_face() {
    let (m, _) = blend_model();
    let (t, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    let line = t
        .lines()
        .find(|l| l.contains("=IFCEXTRUDEDAREASOLIDTAPERED("))
        .unwrap();
    let args = line.split_once('(').unwrap().1.trim_end_matches(");");
    let first = args.split(',').next().unwrap();
    let last = args.rsplit(',').next().unwrap();
    let broken = line.replace(&format!(",{last});"), &format!(",{first});"));
    let bad = t.replacen(line, &broken, 1);
    let rep = validate_ifc(bad.as_bytes());
    assert!(rep.errors.iter().any(|e| e.rule == "taper-profiles"), "{:?}", rep.errors);

    let mut mm = Model::open(":memory:").unwrap();
    let l = mm.add_level("L1", 0.0).unwrap();
    mass(&mut mm, l);
    let (t, _) = export_ifc_with(&mm, &opts(IfcSchema::Ifc4)).unwrap();
    let face = t
        .lines()
        .find(|l| l.contains("=IFCINDEXEDPOLYGONALFACE(("))
        .unwrap();
    let (head, _) = face.split_once("((").unwrap();
    let bad = t.replacen(face, &format!("{head}((1,2));"), 1);
    let rep = validate_ifc(bad.as_bytes());
    assert!(rep.errors.iter().any(|e| e.rule == "face-index"), "{:?}", rep.errors);
}

fn mass(m: &mut Model, l: i64) -> i64 {
    m.add_mass(&MassSpec {
        level: l,
        name: "Tower".into(),
        void: false,
        inplace: false,
        form: Form::Cuboid {
            lo: (0.0, 0.0, 0.0),
            hi: (2.0, 3.0, 4.0),
        },
    })
    .unwrap()
}

#[test]
fn mass_forms_are_marked_proxies_with_polygonal_bodies() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    mass(&mut m, l);
    let (t, named) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    assert!(!named.iter().any(|w| w.contains("left out")), "{named:?}");
    assert_eq!(count(&t, "IFCPOLYGONALFACESET"), 1);
    assert_eq!(count(&t, "IFCINDEXEDPOLYGONALFACE"), 6, "one face per box side");
    assert!(t.contains("'Tower',$,'cuboid'"), "ObjectType is the form kind");
    assert!(t.contains("'DDC_MassForm'"));
    assert_eq!(count(&t, "IFCELEMENTQUANTITY"), 0, "a conceptual form is not a quantity of the building");
    let rep = validate_ifc(t.as_bytes());
    assert!(rep.is_clean(), "{:?}", rep.errors);
    // without the mark: another program's proxy, read as a body
    let plan = plan_bytes(t.replace("'DDC_MassForm'", "'Foreign_Mass'").as_bytes()).unwrap();
    assert_eq!((plan.masses.len(), plan.meshes.len()), (0, 1), "{:?}", plan.report.skipped);
    assert!((volume(&plan.meshes[0]) - 24.0).abs() < 1e-6);
    let (lo, hi) = pbox(&plan.meshes[0]);
    assert!(lo.len() < 1e-9 && (hi - v3(2.0, 3.0, 4.0)).len() < 1e-9);
    // IFC2X3: faceted brep of the same faces
    let (t2, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap();
    assert!(!t2.contains("POLYGONALFACE"));
    assert_eq!(count(&t2, "IFCFACETEDBREP"), 1);
    let rep = validate_ifc(t2.as_bytes());
    assert!(rep.is_clean(), "{:?}", rep.errors);
}

/// The own import makes masses again, on their level, with the cut of a void form; nothing of
/// them becomes a building element or a clash.
#[test]
fn masses_come_back_as_masses() {
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("L1", 0.0).unwrap();
        let l2 = m.add_level("L2", 3.5).unwrap();
        let plain = mass(&mut m, l2);
        let cube = |lo: (f64, f64, f64), hi: (f64, f64, f64)| Form::Cuboid { lo, hi };
        let mut add = |name: &str, void: bool, inplace: bool, form: Form| {
            m.add_mass(&MassSpec { level: l2, name: name.into(), void, inplace, form }).unwrap()
        };
        let base = add("Base", false, true, cube((10.0, 0.0, 0.0), (14.0, 4.0, 4.0)));
        let void = add("Hole", true, false, cube((11.0, 1.0, -1.0), (12.0, 2.0, 5.0)));
        m.join_geometry(("mass", base), ("mass", void)).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
        m.add_wall(&WallSpec {
            a: (-1.0, 1.0),
            b: (5.0, 1.0),
            level: l2,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
        let (t, named) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert!(!named.iter().any(|w| w.contains("mass")), "{named:?}");
        let mut back = Model::open(":memory:").unwrap();
        crate::ifc::import_ifc(&mut back, t.as_bytes()).unwrap();
        let of = |m: &Model, name: &str| m.masses().unwrap().into_iter().find(|i| m.mass(*i).unwrap().name == name).unwrap();
        assert_eq!(back.masses().unwrap().len(), 2, "{schema:?}");
        for (id, name) in [(plain, "Tower"), (base, "Base")] {
            let (was, now) = (m.joined_body("mass", id).unwrap(), back.joined_body("mass", of(&back, name)).unwrap());
            assert!((was.volume() - now.volume()).abs() < 1e-6, "{name}: {} vs {}", was.volume(), now.volume());
            let ((a, b), (c, d)) = (was.bbox().unwrap(), now.bbox().unwrap());
            assert!((a - c).len() < 1e-6 && (b - d).len() < 1e-6, "{name}: box");
        }
        assert!((back.joined_body("mass", of(&back, "Base")).unwrap().volume() - 60.0).abs() < 1e-6);
        assert_eq!(back.mass(of(&back, "Tower")).unwrap().form, m.mass(plain).unwrap().form);
        assert!(back.mass(of(&back, "Base")).unwrap().inplace && !back.mass(of(&back, "Tower")).unwrap().inplace);
        assert_eq!(back.imported_meshes(None).unwrap().len() + back.solids(None).unwrap().len(), 0);
        let clashes = |m: &Model| m.clash_find(&ddc_model::ClashParams::default()).unwrap().len();
        assert_eq!(clashes(&back), clashes(&m));
        // the same file again changes nothing
        crate::ifc::import_ifc(&mut back, t.as_bytes()).unwrap();
        assert_eq!(back.masses().unwrap().len(), 2);
    }
}

/// Masses of a file in another unit come back; a body changed by another program counts more
/// than the kept mark, and so does the body of a mass another element cuts.
#[test]
fn the_drawn_body_of_a_mass_counts() {
    use crate::ifc::LengthUnit;
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L1", 0.0).unwrap();
    let l = m.add_level("L2", 3.5).unwrap();
    let id = mass(&mut m, l);
    for unit in [LengthUnit::Millimetre, LengthUnit::Foot, LengthUnit::Inch] {
        let o = IfcOptions { length_unit: Some(unit), ..opts(IfcSchema::Ifc4) };
        let (t, _) = export_ifc_with(&m, &o).unwrap();
        let plan = plan_bytes(t.as_bytes()).unwrap();
        assert_eq!((plan.masses.len(), plan.meshes.len()), (1, 0), "{unit:?}: {:?}", plan.report.warnings);
        assert_eq!(plan.masses[0].spec.form, m.mass(id).unwrap().form, "{unit:?}");
    }
    let (t, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    let json = |x: f64, h: f64| Form::Cuboid { lo: (x, 0.0, 0.0), hi: (x + 2.0, 3.0, h) }.to_json().to_string();
    for (x, h) in [(1.0, 4.0), (0.0, 4.5)] {
        let other = t.replace(&json(0.0, 4.0), &json(x, h));
        assert_ne!(other, t);
        let plan = plan_bytes(other.as_bytes()).unwrap();
        assert_eq!((plan.masses.len(), plan.meshes.len()), (0, 1));
        assert!(plan.report.warnings.iter().any(|w| w.contains("changed by another program")), "{:?}", plan.report.warnings);
        assert!((volume(&plan.meshes[0]) - 24.0).abs() < 1e-6);
    }
    let wt = m.add_wall_type("W", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let wall = m
        .add_wall(&WallSpec { a: (-1.0, 1.0), b: (5.0, 1.0), level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    m.join_geometry(("mass", id), ("wall", wall)).unwrap();
    let want = m.joined_body("mass", id).unwrap().volume();
    assert!(want < 23.0, "the wall cuts the mass: {want}");
    let (t, named) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    assert!(named.iter().any(|w| w.contains("is cut by another element")), "{named:?}");
    let plan = plan_bytes(t.as_bytes()).unwrap();
    assert_eq!((plan.masses.len(), plan.meshes.len()), (0, 1));
    assert!((volume(&plan.meshes[0]) - want).abs() < 1e-4);
}

/// Round masses with round void forms, enough faces for the mesh boolean: the untouched file is
/// read as the same mass.
#[test]
fn a_round_mass_with_round_voids_comes_back() {
    let round = |x: f64, rad: f64, z0: f64, h: f64| Form::Extrude {
        ring: (0..80)
            .map(|i| (i as f64 * std::f64::consts::TAU / 80.0).sin_cos())
            .map(|(s, c)| (x + rad * c, rad * s))
            .collect(),
        z0,
        h,
        ids: vec![],
    };
    for voids in [vec![0.3], vec![-2.1, 2.2]] {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("L1", 0.0).unwrap();
        let l = m.add_level("L2", 3.5).unwrap();
        let mut add = |name: &str, void: bool, form: Form| {
            m.add_mass(&MassSpec { level: l, name: name.into(), void, inplace: false, form }).unwrap()
        };
        let id = add("Drum", false, round(0.0, 5.0, 0.0, 6.0));
        let cuts: Vec<i64> = voids.iter().map(|x| add("Hole", true, round(*x, 1.3, 2.0, 5.0))).collect();
        for c in cuts {
            m.join_geometry(("mass", id), ("mass", c)).unwrap();
        }
        let body = m.mass_body(id).unwrap();
        assert!(body.polys.len() * body.polys.len() >= ddc_geom::csg2::MESH_PAIRS, "{}", body.polys.len());
        let want = m.joined_body("mass", id).unwrap().volume();
        assert!(want < body.volume() - 1.0);
        let (t, named) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
        assert!(!named.iter().any(|w| w.contains("mass")), "{named:?}");
        let plan = plan_bytes(t.as_bytes()).unwrap();
        let got = (plan.masses.len(), plan.meshes.len());
        assert_eq!(got, (1, 0), "{} voids: {:?}", voids.len(), plan.report.warnings);
        assert!((plan.masses[0].spec.form.eval().unwrap().volume() - want).abs() < 1e-5);
    }
}

/// A mass that is cut in one version of the file and whole in the next stands once in the
/// project, and undo brings the earlier row back.
#[test]
fn a_mass_cut_and_whole_again_is_one_element() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let id = mass(&mut m, l);
    let wt = m.add_wall_type("W", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let wall = m
        .add_wall(&WallSpec { a: (-1.0, 1.0), b: (5.0, 1.0), level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    let whole = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    m.join_geometry(("mass", id), ("wall", wall)).unwrap();
    let cut = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    let rows = |m: &Model| (m.masses().unwrap().len(), m.imported_meshes(None).unwrap().len());
    let mut back = Model::open(":memory:").unwrap();
    let read = |back: &mut Model, t: &str| crate::ifc::import_ifc(back, t.as_bytes()).map(|_| ()).unwrap();
    read(&mut back, &cut);
    assert_eq!(rows(&back), (0, 1));
    read(&mut back, &whole);
    assert_eq!(rows(&back), (1, 0), "the plain body goes");
    read(&mut back, &cut);
    assert_eq!(rows(&back), (0, 1), "the mass goes");
    back.undo().unwrap();
    assert_eq!(rows(&back), (1, 0));
    back.undo().unwrap();
    assert_eq!(rows(&back), (0, 1));
    back.undo().unwrap();
    assert_eq!(rows(&back), (0, 0));
    assert!(back.check_integrity().unwrap().is_empty());
}

/// A mass the next file no longer has goes; painted here it stays, as a conflict.
#[test]
fn a_painted_mass_is_not_removed_with_the_file() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let id = mass(&mut m, l);
    let with = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    m.delete_mass(id).unwrap();
    let without = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    for paint in [false, true] {
        let mut back = Model::open(":memory:").unwrap();
        crate::ifc::import_ifc(&mut back, with.as_bytes()).unwrap();
        let id = back.masses().unwrap()[0];
        if paint {
            let face = back.mass_faces(id).unwrap()[0].tag;
            back.paint_face(id, face, Some("brick")).unwrap();
        }
        let policy = ddc_model::source::Policy { delete_removed: true, allow_mass_change: false };
        crate::ifc::import_plan(&mut back, plan_bytes(without.as_bytes()).unwrap(), policy).unwrap();
        assert_eq!(back.masses().unwrap().len(), usize::from(paint));
        assert_eq!(back.conflicts(None).unwrap().len(), usize::from(paint));
    }
}

/// Closed box of edge `n` cells of size `h`, each side an n x n grid of triangle pairs.
fn grid_box(n: u32, h: f64) -> (Vec<V3>, Vec<[u32; 3]>) {
    let mut ids: HashMap<[u32; 3], u32> = HashMap::new();
    let mut pos = vec![];
    let mut at = |k: [u32; 3], pos: &mut Vec<V3>| {
        *ids.entry(k).or_insert_with(|| {
            pos.push(v3(k[0] as f64 * h, k[1] as f64 * h, k[2] as f64 * h));
            pos.len() as u32 - 1
        })
    };
    let mut tris = vec![];
    for a in 0..3 {
        let (u, w) = ((a + 1) % 3, (a + 2) % 3);
        for side in [0, n] {
            for i in 0..n {
                for j in 0..n {
                    let key = |di: u32, dj: u32| {
                        let mut k = [0u32; 3];
                        k[a] = side;
                        k[u] = i + di;
                        k[w] = j + dj;
                        k
                    };
                    let q = [key(0, 0), key(1, 0), key(1, 1), key(0, 1)].map(|k| at(k, &mut pos));
                    if side == n {
                        tris.push([q[0], q[1], q[2]]);
                        tris.push([q[0], q[2], q[3]]);
                    } else {
                        tris.push([q[0], q[2], q[1]]);
                        tris.push([q[0], q[3], q[2]]);
                    }
                }
            }
        }
    }
    (pos, tris)
}

#[test]
fn planar_merge_finds_sides_and_holes() {
    let (pos, tris) = grid_box(12, 0.25);
    let faces = merge_planar(&pos, &tris);
    assert_eq!(faces.len(), 6);
    assert!(faces.iter().all(|(o, h)| o.len() == 48 && h.is_empty()));
    // a flat 3 x 3 grid without its middle cell: one face with one hole
    let p: Vec<V3> = (0..16).map(|k| v3((k % 4) as f64, (k / 4) as f64, 0.0)).collect();
    let mut t = vec![];
    for i in 0..3u32 {
        for j in 0..3u32 {
            if (i, j) == (1, 1) {
                continue;
            }
            let c = |di: u32, dj: u32| (j + dj) * 4 + i + di;
            t.push([c(0, 0), c(1, 0), c(1, 1)]);
            t.push([c(0, 0), c(1, 1), c(0, 1)]);
        }
    }
    let f = merge_planar(&p, &t);
    assert_eq!(f.len(), 1);
    assert_eq!((f[0].0.len(), f[0].1.len(), f[0].1[0].len()), (12, 1, 4));
    // a bent strip stays two faces
    let q = vec![v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), v3(1.0, 1.0, 0.1), v3(0.0, 1.0, 0.0)];
    assert_eq!(merge_planar(&q, &[[0, 1, 2], [0, 2, 3]]).len(), 2);
}

#[test]
fn large_imported_mesh_is_a_polygonal_face_set() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let (pos, tris) = grid_box(12, 0.25);
    assert!(tris.len() >= super::LARGE);
    let pb: Vec<u8> = pos
        .iter()
        .flat_map(|p| [p.x, p.y, p.z])
        .flat_map(f64::to_le_bytes)
        .collect();
    let ib: Vec<u8> = tris.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
    m.sql()
        .execute(
            "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,'Generic','grid',?2,?3)",
            rusqlite::params![l, pb, ib],
        )
        .unwrap();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert_eq!(count(&t, "IFCPOLYGONALFACESET"), 1);
        assert_eq!(count(&t, "IFCINDEXEDPOLYGONALFACE"), 6);
        let rep = validate_ifc(t.as_bytes());
        assert!(rep.is_clean(), "{:?}", rep.errors);
        let plan = plan_bytes(t.as_bytes()).unwrap();
        assert_eq!(plan.meshes.len(), 1);
        assert!((volume(&plan.meshes[0]) - 27.0).abs() < 1e-6);
    }
    let (t2, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap();
    assert!(!t2.contains("POLYGONALFACE") && t2.contains("IFCFACETEDBREP"));
    assert!(validate_ifc(t2.as_bytes()).is_clean());
}
