// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Runs the `ddc` binary on a small project built here and on its IFC export.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::{LayerSpec, Model, WallSpec};
use serde_json::Value;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Project with one level and three walls, plus its IFC export.
fn fixture(dir: &Path) -> (PathBuf, PathBuf) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    m.add_level("L1", 3.0).unwrap();
    let layers = [LayerSpec {
        material: "masonry".into(),
        thickness: 0.2,
    }];
    let wt = m.add_wall_type("W200", &layers).unwrap();
    for (a, b) in [
        ((0.0, 0.0), (5.0, 0.0)),
        ((5.0, 0.0), (5.0, 4.0)),
        ((5.0, 4.0), (0.0, 4.0)),
    ] {
        let w = WallSpec {
            a,
            b,
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        };
        m.add_wall(&w).unwrap();
    }
    let ddc = dir.join("fixture.ddc");
    m.save_project_to(&ddc, &mut |_, _| Ok(())).unwrap();
    let ifc = dir.join("fixture.ifc");
    ddc_io::ifc::write_ifc_file(&m, &ifc).unwrap();
    (ddc, ifc)
}

fn ddc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
        .args(args)
        .arg("--quiet")
        .output()
        .unwrap()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not json ({e}): {}",
            String::from_utf8_lossy(&o.stdout)
        )
    })
}

#[test]
fn info_json_schema() {
    let d = tmp("info");
    let (ddc_file, _) = fixture(&d);
    let o = ddc(&["info", s(&ddc_file), "--json"]);
    assert_eq!(o.status.code(), Some(0));
    let v = json(&o);
    assert_eq!(v["schema"], "ddc-cli-info/1");
    assert_eq!(v["kind"], "ddc");
    let c = v["counts"].as_object().unwrap();
    for k in [
        "level",
        "wall_type",
        "wall",
        "opening",
        "slab",
        "room",
        "mesh",
        "sheet",
    ] {
        assert!(c[k].is_i64(), "counts.{k}");
    }
    assert_eq!(c["wall"], 3);
    assert_eq!(c["level"], 2);
    let lv = v["levels"].as_array().unwrap();
    assert_eq!(lv.len(), 2);
    assert_eq!(lv[1]["name"], "L1");
    assert_eq!(lv[1]["elevation"], 3.0);
    assert!(v["warnings"].is_array());
    assert_eq!(v["warnings_total"], v["warnings"].as_array().unwrap().len());
}

#[test]
fn info_reads_ifc() {
    let d = tmp("info_ifc");
    let (_, ifc) = fixture(&d);
    let v = json(&ddc(&["info", s(&ifc), "--json"]));
    assert_eq!(v["kind"], "ifc");
    assert_eq!(v["counts"]["wall"], 3);
}

#[test]
fn info_text_and_failure() {
    let d = tmp("info_text");
    let (ddc_file, _) = fixture(&d);
    let o = ddc(&["info", s(&ddc_file)]);
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stdout).contains("wall: 3"));
    let o = ddc(&["info", s(&d.join("none.ifc")), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(json(&o)["error"].as_str().unwrap().contains("not found"));
}

#[test]
fn info_error_goes_to_stderr_not_stdout() {
    let d = tmp("info_err_stream");
    let (ddc_file, _) = fixture(&d);
    let o = ddc(&["info", s(&d.join("none.ifc"))]);
    assert_eq!(o.status.code(), Some(2));
    assert!(o.stdout.is_empty(), "stdout: {}", String::from_utf8_lossy(&o.stdout));
    assert!(String::from_utf8_lossy(&o.stderr).contains("error"));
    let o = ddc(&["info", s(&ddc_file)]);
    assert!(o.stderr.is_empty() && !o.stdout.is_empty());
}

#[test]
fn open_exports_all_formats() {
    let d = tmp("open");
    let (ddc_file, _) = fixture(&d);
    let (a, b, c) = (d.join("o.ifc"), d.join("o.xlsx"), d.join("o.csv"));
    let o = ddc(&[
        "open",
        s(&ddc_file),
        "--export",
        "ifc",
        s(&a),
        "--export",
        "xlsx",
        s(&b),
        "--export",
        "csv",
        s(&c),
        "--json",
    ]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let v = json(&o);
    assert_eq!(v["schema"], "ddc-cli-log/1");
    assert_eq!(v["status"], "ok");
    assert_eq!(v["steps"].as_array().unwrap().len(), 4);
    assert!(std::fs::read_to_string(&a)
        .unwrap()
        .starts_with("ISO-10303-21"));
    assert!(std::fs::metadata(&b).unwrap().len() > 0);
    let csv = std::fs::read_to_string(&c).unwrap();
    assert!(csv.starts_with("category,id,level,global_id,"), "{csv}");
    assert_eq!(csv.lines().filter(|l| l.starts_with("wall,")).count(), 3);
    // no temporary files are left next to the outputs
    assert!(std::fs::read_dir(&d).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .ends_with(".ddc-tmp")));
}

#[test]
fn open_exports_the_journal_as_json_and_csv() {
    let d = tmp("journal");
    let (ddc_file, _) = fixture(&d);
    let (j, c) = (d.join("j.json"), d.join("j.csv"));
    let o = ddc(&["open", s(&ddc_file), "--export", "journal", s(&j), "--export", "journal-csv", s(&c)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let rows: Value = serde_json::from_str(&std::fs::read_to_string(&j).unwrap()).unwrap();
    let rows = rows.as_array().unwrap();
    assert!(rows.iter().filter(|r| r["kind"] == "wall_add").count() >= 3, "{rows:?}");
    assert!(rows.windows(2).all(|w| w[0]["seq"].as_i64() < w[1]["seq"].as_i64()));
    let csv = std::fs::read_to_string(&c).unwrap();
    assert!(csv.starts_with("seq,kind,element,name,actor,title,why
"), "{csv}");
    assert_eq!(csv.lines().count(), rows.len() + 1);
}

#[test]
fn crs_flag_writes_the_map_conversion_into_ifc() {
    let d = tmp("crs");
    let (ddc_file, _) = fixture(&d);
    let (plain, geo) = (d.join("a.ifc"), d.join("b.ifc"));
    let o = ddc(&["open", s(&ddc_file), "--export", "ifc", s(&plain)]);
    assert_eq!(o.status.code(), Some(0));
    assert!(!std::fs::read_to_string(&plain).unwrap().contains("IFCMAPCONVERSION"));
    let o = ddc(&["open", s(&ddc_file), "--crs", "EPSG:25832", "--export", "ifc", s(&geo)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    let t = std::fs::read_to_string(&geo).unwrap();
    assert!(t.contains("IFCPROJECTEDCRS('EPSG:25832'"), "no CRS");
    assert!(t.contains("IFCMAPCONVERSION"));
    let o = ddc(&["open", s(&ddc_file), "--crs", "bogus", "--export", "ifc", s(&geo)]);
    assert_ne!(o.status.code(), Some(0));
}

#[test]
fn open_exports_the_estimate_workbook() {
    let d = tmp("estimate");
    let (ddc_file, _) = fixture(&d);
    let out = d.join("est.xlsx");
    let o = ddc(&["open", s(&ddc_file), "--export", "estimate", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let b = std::fs::read(&out).unwrap();
    assert!(b.starts_with(b"PK"), "an xlsx is a zip");
    // the same model has three one-layer walls, each a row of the Layers sheet
    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut sheet = String::new();
    std::io::Read::read_to_string(&mut z.by_name("xl/worksheets/sheet3.xml").unwrap(), &mut sheet).unwrap();
    assert_eq!(sheet.matches("<row ").count(), 4, "header and three layers");
}

#[test]
fn the_estimate_export_warns_that_a_layer_has_no_rate() {
    let d = tmp("estimate-gap");
    let (ddc_file, _) = fixture(&d);
    let out = d.join("est.xlsx");
    let o = ddc(&["open", s(&ddc_file), "--export", "estimate", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let v = json(&o);
    let step = v["steps"].as_array().unwrap().iter().find(|x| x["step"] == "export:estimate").unwrap();
    let w = step["warnings"].as_array().unwrap();
    assert_eq!(w.len(), 1, "{step}");
    let w = w[0].as_str().unwrap();
    assert!(w.contains("INCOMPLETE") && w.contains("masonry"), "{w}");
    // without --json the same warning is printed under the step
    let out2 = d.join("est2.xlsx");
    let o = ddc(&["open", s(&ddc_file), "--export", "estimate", s(&out2)]);
    let t = String::from_utf8_lossy(&o.stdout);
    assert!(t.contains("warning: INCOMPLETE") && t.contains("masonry"), "{t}");
}

#[test]
fn open_exports_the_cobie_workbook() {
    let d = tmp("cobie");
    let (ddc_file, _) = fixture(&d);
    let out = d.join("cobie.xlsx");
    let o = ddc(&["open", s(&ddc_file), "--export", "cobie", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let read = |z: &mut zip::ZipArchive<std::fs::File>, name: &str| {
        let mut t = String::new();
        std::io::Read::read_to_string(&mut z.by_name(name).unwrap(), &mut t).unwrap();
        t
    };
    let book = read(&mut z, "xl/workbook.xml");
    for name in ["Facility", "Floor", "Space", "Type", "Component", "Contact"] {
        assert!(book.contains(&format!("name=\"{name}\"")), "no sheet {name}: {book}");
    }
    assert_eq!(read(&mut z, "xl/worksheets/sheet2.xml").matches("<row ").count(), 3, "header and two floors");
    assert_eq!(read(&mut z, "xl/worksheets/sheet5.xml").matches("<row ").count(), 4, "header and three walls");
}

#[test]
fn open_exports_meshes_and_reads_them_back() {
    use ddc_io::meshx::{self, Units};
    let d = tmp("mesh");
    let (ddc_file, _) = fixture(&d);
    let (st, ob) = (d.join("o.stl"), d.join("o.obj"));
    let o = ddc(&["open", s(&ddc_file), "--export", "stl:mm", s(&st), "--export", "obj", s(&ob), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let (a, _) = ddc_io::stl::read_bytes(&std::fs::read(&st).unwrap(), "o.stl", Units::Millimetre, None).unwrap();
    let (b, w) = ddc_io::obj::read_file(&ob, ddc_io::obj::ObjOptions::default(), None).unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(b.parts.len(), 3, "one group per wall");
    assert!(b.parts.iter().all(|p| p.key.starts_with("wall:")));
    assert_eq!(a.triangle_count(), b.triangle_count());
    let ((alo, ahi), (blo, bhi)) = (a.bbox().unwrap(), b.bbox().unwrap());
    for k in 0..3 {
        assert!((alo[k] - blo[k]).abs() < 1e-3 && (ahi[k] - bhi[k]).abs() < 1e-3);
    }
    assert!((ahi[2] - alo[2] - 3.0).abs() < 1e-3, "walls are 3 m high");
    // a mesh file is an input too: the OBJ comes in as three generic elements
    let csv = d.join("back.csv");
    let o = ddc(&["open", s(&ob), "--export", "csv", s(&csv), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let text = std::fs::read_to_string(&csv).unwrap();
    assert_eq!(text.lines().filter(|l| l.starts_with("mesh,")).count(), 3, "{text}");
    let (set, _) = meshx::read_file(&ob, None).unwrap();
    assert_eq!(set.triangle_count(), b.triangle_count());
}

/// Project with a pipe bend solid (exact faces), a blend and two sheets.
fn exact_fixture(dir: &Path) -> (PathBuf, f64) {
    use ddc_geom::arc::BulgeRing;
    use ddc_geom::gsolid::{Form, Frame, Path3, Section};
    use ddc_geom::math::{v2, v3};
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let t8 = std::f64::consts::FRAC_PI_8.tan();
    let circle = BulgeRing {
        pts: vec![v2(0.1, 0.0), v2(-0.1, 0.0)],
        bulges: vec![1.0, 1.0],
    };
    let bend = Form::Sweep {
        profile: Section { outer: circle, holes: vec![] },
        path: Path3 {
            pts: vec![v3(0.0, 0.0, 0.5), v3(2.0, 0.0, 0.5), v3(3.0, 1.0, 0.5), v3(3.0, 3.0, 0.5)],
            bulges: vec![0.0, t8, 0.0],
            smooth: None,
        },
    };
    let square = |a: f64| BulgeRing {
        pts: vec![v2(-a, -a), v2(a, -a), v2(a, a), v2(-a, a)],
        bulges: vec![0.0; 4],
    };
    let hopper = Form::Blend {
        bottom: square(1.0),
        top: square(0.5),
        height: 1.0,
    };
    let mut vol = 0.0;
    for (name, form) in [("bend", bend), ("hopper", hopper)] {
        let id = m
            .add_solid(&ddc_model::SolidSpec {
                level: lv,
                name: name.into(),
                void: false,
                material: String::new(),
                frame: Frame::default(),
                form,
                ifc: None,
            })
            .unwrap();
        vol += m.solid_quantities(id).unwrap().unwrap().volume;
    }
    m.add_sheet(&ddc_model::SheetDef::new("A-101", "Plan")).unwrap();
    m.add_sheet(&ddc_model::SheetDef::new("A-102", "Sections")).unwrap();
    let p = dir.join("exact.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    (p, vol)
}

#[test]
fn open_exports_step_3mf_and_svg() {
    let d = tmp("exact");
    let (src, vol) = exact_fixture(&d);
    let (st, tm, sv) = (d.join("o.step"), d.join("o.3mf"), d.join("o.svg"));
    let o = ddc(&[
        "open", s(&src), "--export", "step", s(&st), "--export", "3mf:cm", s(&tm), "--export", "svg", s(&sv), "--json",
    ]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(json(&o)["status"], "ok");
    // STEP: exact B-spline faces of the bend, planes of the hopper, same volume
    let text = std::fs::read_to_string(&st).unwrap();
    assert!(text.contains("FILE_SCHEMA(('AUTOMOTIVE_DESIGN"));
    assert!(text.contains("B_SPLINE_SURFACE"), "the bend has exact faces");
    assert!(text.contains("SI_UNIT(.MILLI.,.METRE.)"));
    let (doc, warns) = ddc_io::step::read_exact(text.as_bytes()).unwrap();
    assert!(warns.is_empty(), "{warns:?}");
    assert_eq!(doc.parts.len(), 2);
    let got: f64 = doc.parts.iter().map(|p| ddc_io::exact::volume(&p.body).unwrap()).sum();
    assert!((got - vol).abs() <= 1e-3 * vol, "{got} vs {vol}");
    // 3MF: a zip with the core model part in centimetres, two objects
    let mut z = zip::ZipArchive::new(std::fs::File::open(&tm).unwrap()).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut z.by_name("3D/3dmodel.model").unwrap(), &mut xml).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "model");
    assert_eq!(root.attribute("unit"), Some("centimeter"));
    assert_eq!(doc.descendants().filter(|n| n.has_tag_name("object")).count(), 2);
    // SVG: one file per sheet, each parses and has lines
    let other = d.join("o-A-102.svg");
    for p in [&sv, &other] {
        let t = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let x = roxmltree::Document::parse(&t).unwrap();
        assert_eq!(x.root_element().tag_name().name(), "svg");
        assert!(x.descendants().any(|n| ["polyline", "polygon"].iter().any(|t| n.has_tag_name(*t))), "no line in {}", p.display());
    }
    // a unit the format does not know is refused before anything is written
    let bad = ddc(&["open", s(&src), "--export", "3mf:yd", s(&d.join("x.3mf"))]);
    assert_ne!(bad.status.code(), Some(0));
}

#[test]
fn open_exports_a_freeform_shell_to_step_exactly() {
    use ddc_geom::math::v3;
    use ddc_geom::nurbs::{Surface, Trim};
    let d = tmp("freeform-step");
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let ctrl = (0..9).map(|k| v3(2.0 * (k / 3) as f64, 2.0 * (k % 3) as f64, if k == 4 { 1.0 } else { 0.0 })).collect();
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    m.add_freeform(&ddc_model::FreeformSpec {
        level: lv,
        name: "canopy".into(),
        material: String::new(),
        surface: Surface::new(2, 2, knots.clone(), knots, 3, 3, ctrl, vec![1.0; 9]).unwrap(),
        thickness: 0.2,
        side: ddc_model::ShellSide::Normal,
        trim: Trim::default(),
        origin: "points".into(),
    })
    .unwrap();
    let src = d.join("ff.ddc");
    m.save_project_to(&src, &mut |_, _| Ok(())).unwrap();
    let st = d.join("ff.step");
    let o = ddc(&["open", s(&src), "--export", "step", s(&st), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let text = std::fs::read_to_string(&st).unwrap();
    assert!(text.contains("B_SPLINE_SURFACE_WITH_KNOTS"), "the patch is written as NURBS");
    assert!(text.contains("MANIFOLD_SOLID_BREP") && text.contains("CLOSED_SHELL"), "the shell is a solid");
    let (doc, _) = ddc_io::step::read_exact(text.as_bytes()).unwrap();
    assert_eq!(doc.parts.len(), 1);
    assert_eq!(doc.parts[0].body.faces.len(), 6, "two offset faces and four ruled sides");
}

#[test]
fn open_ifc_to_csv() {
    let d = tmp("open_ifc");
    let (_, ifc) = fixture(&d);
    let out = d.join("e.csv");
    let o = ddc(&["open", s(&ifc), "--export", "csv", s(&out)]);
    assert_eq!(o.status.code(), Some(0));
    assert!(std::fs::read_to_string(&out).unwrap().contains("wall,"));
}

#[test]
fn ifc_export_keeps_input_schema_or_the_chosen_one() {
    let d = tmp("ifc_schema");
    let (_, ifc4x3) = fixture(&d);
    let schema = |p: &Path| {
        let t = std::fs::read_to_string(p).unwrap();
        let at = t.find("FILE_SCHEMA").unwrap();
        t[at..].split('\'').nth(1).unwrap().to_string()
    };
    let out = |n: &str| d.join(n);
    // an IFC2X3 input stays IFC2X3 unless a schema is named
    let o = ddc(&["open", s(&ifc4x3), "--export", "ifc2x3", s(&out("a23.ifc"))]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    assert_eq!(schema(&out("a23.ifc")), "IFC2X3");
    let o = ddc(&["open", s(&out("a23.ifc")), "--export", "ifc", s(&out("b.ifc"))]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    assert_eq!(schema(&out("b.ifc")), "IFC2X3");
    let o = ddc(&["open", s(&out("a23.ifc")), "--export", "ifc4", s(&out("c.ifc"))]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(schema(&out("c.ifc")), "IFC4");
    let o = ddc(&["open", s(&out("c.ifc")), "--export", "ifc", s(&out("d.ifc"))]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(schema(&out("d.ifc")), "IFC4");
    let o = ddc(&["open", s(&out("c.ifc")), "--export", "ifc4x3", s(&out("e.ifc"))]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(schema(&out("e.ifc")), "IFC4X3_ADD2");
    // a project has no source schema: the newest one
    let o = ddc(&["open", s(&d.join("fixture.ddc")), "--export", "ifc", s(&out("f.ifc"))]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(schema(&out("f.ifc")), "IFC4X3_ADD2");
}

#[test]
fn ifc_export_takes_the_length_unit_of_the_file() {
    let d = tmp("ifc_unit");
    let (ddc_file, _) = fixture(&d);
    let out = |n: &str| d.join(n);
    let o = ddc(&["open", s(&ddc_file), "--export", "ifc:mm", s(&out("mm.ifc"))]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    let t = std::fs::read_to_string(out("mm.ifc")).unwrap();
    assert!(t.contains("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)"), "no millimetre unit");
    assert!(t.contains("5000.,4000."), "the 5 x 4 m corner is not in millimetres");
    // the file reads back to the same walls
    let o = ddc(&["info", s(&out("mm.ifc")), "--json"]);
    assert_eq!(o.status.code(), Some(0));
    let v = json(&o);
    assert_eq!(v["counts"]["wall"], 3, "{v}");
    assert_eq!(v["levels"][1]["elevation"], 3.0, "{v}");
    let o = ddc(&["open", s(&ddc_file), "--export", "ifc4:ft", s(&out("ft.ifc"))]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    assert!(std::fs::read_to_string(out("ft.ifc")).unwrap().contains("'FOOT'"));
    let o = ddc(&["open", s(&ddc_file), "--export", "ifc:yard", s(&out("y.ifc"))]);
    assert_eq!(o.status.code(), Some(2));
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(said.contains("expected m, mm, cm, ft or in"), "{said}");
}

#[test]
fn ifc_and_ifc4x3_of_a_project_are_the_same_file_with_a_real_date_and_the_writer() {
    let d = tmp("ifc_one_writer");
    let (_, _) = fixture(&d);
    let fx = d.join("fixture.ddc");
    for n in ["a", "b"] {
        let fmt = if n == "a" { "ifc" } else { "ifc4x3" };
        let o = ddc(&["open", s(&fx), "--export", fmt, s(&d.join(format!("{n}.ifc")))]);
        assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    }
    let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
    let (a, b) = (read("a.ifc"), read("b.ifc"));
    let body = |t: &str| t.split_once("DATA;").unwrap().1.to_string();
    assert_eq!(body(&a), body(&b), "`ifc` and `ifc4x3` write different data");
    let line = a.lines().find(|l| l.starts_with("FILE_NAME")).unwrap();
    assert!(!line.contains("1970-01-01"), "{line}");
    assert!(line.contains(&format!("'OpenConstructionDesign {}'", env!("CARGO_PKG_VERSION"))), "{line}");
}

#[test]
fn refuses_to_overwrite_input() {
    let d = tmp("refuse");
    let (ddc_file, ifc) = fixture(&d);
    let before = std::fs::read(&ifc).unwrap();
    let o = ddc(&["open", s(&ifc), "--export", "ifc", s(&ifc)]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stdout).contains("refusing to overwrite"));
    assert_eq!(std::fs::read(&ifc).unwrap(), before);
    // the same file spelled differently
    let sneaky = d.join("sub").join("..").join("fixture.ifc");
    std::fs::create_dir_all(d.join("sub")).unwrap();
    let o = ddc(&["open", s(&ifc), "--export", "ifc", s(&sneaky)]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(std::fs::read(&ifc).unwrap(), before);
    // one export refused, one written: partial
    let good = d.join("good.csv");
    let o = ddc(&[
        "open",
        s(&ddc_file),
        "--export",
        "csv",
        s(&ddc_file),
        "--export",
        "csv",
        s(&good),
    ]);
    assert_eq!(o.status.code(), Some(1));
    assert!(good.is_file());
    assert!(Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
        .args(["info", s(&ddc_file), "--quiet"])
        .status()
        .unwrap()
        .success());
}

#[test]
fn usage_errors_exit_2() {
    for a in [
        vec!["open", "x.ifc"],
        vec!["open", "x.ifc", "--export", "dwg", "o"],
        vec!["bogus"],
        vec!["info"],
        vec!["info", "a", "b"],
        vec!["info", "a", "--export", "csv", "o"],
    ] {
        assert_eq!(ddc(&a).status.code(), Some(2), "{a:?}");
    }
    assert_eq!(ddc(&["--help"]).status.code(), Some(0));
    let o = ddc(&["open", "x.txt", "--export", "csv", "o.csv"]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn usage_error_is_one_line_with_a_hint() {
    for a in [vec!["bogus"], vec!["gen"], vec!["info"]] {
        let o = ddc(&a);
        assert_eq!(o.status.code(), Some(2), "{a:?}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.lines().count() <= 2, "{a:?}: {err}");
        assert!(err.starts_with("error: "), "{a:?}: {err}");
        assert!(err.contains("--help"), "{a:?}: {err}");
    }
}

#[test]
fn batch_continues_after_failures() {
    let d = tmp("batch");
    let (ddc_file, ifc) = fixture(&d);
    let jobs = serde_json::json!({"jobs": [
        {"id": "a", "file": "fixture.ddc", "info": true,
         "export": [{"format": "csv", "out": "a.csv"}]},
        {"id": "missing", "file": "nope.ifc", "export": [{"format": "csv", "out": "m.csv"}]},
        {"id": "clobber", "file": "fixture.ifc",
         "export": [{"format": "ifc", "out": "fixture.ifc"}]},
        {"id": "b", "file": "fixture.ifc", "export": [{"format": "xlsx", "out": "b.xlsx"}]},
    ]});
    let jf = d.join("jobs.json");
    std::fs::write(&jf, jobs.to_string()).unwrap();
    let before = std::fs::read(&ifc).unwrap();
    let o = ddc(&["batch", s(&jf), "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    assert_eq!(v["exit"], 1);
    assert_eq!(v["summary"]["ok"], 2);
    assert_eq!(v["summary"]["failed"], 2);
    let st: Vec<&str> = v["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["status"].as_str().unwrap())
        .collect();
    assert_eq!(st, ["ok", "failed", "failed", "ok"]);
    assert_eq!(v["jobs"][0]["info"]["counts"]["wall"], 3);
    assert!(d.join("a.csv").is_file() && d.join("b.xlsx").is_file());
    assert!(!d.join("m.csv").exists());
    assert_eq!(std::fs::read(&ifc).unwrap(), before);
    assert!(ddc_file.is_file());
}

#[test]
fn batch_all_failed_and_bad_file() {
    let d = tmp("batch_bad");
    let jf = d.join("jobs.json");
    std::fs::write(&jf, r#"[{"file": "nope.ifc"}]"#).unwrap();
    assert_eq!(ddc(&["batch", s(&jf)]).status.code(), Some(2));
    std::fs::write(&jf, "not json").unwrap();
    assert_eq!(ddc(&["batch", s(&jf)]).status.code(), Some(2));
    std::fs::write(&jf, "[]").unwrap();
    assert_eq!(ddc(&["batch", s(&jf)]).status.code(), Some(2));
    assert_eq!(
        ddc(&["batch", s(&d.join("absent.json"))]).status.code(),
        Some(2)
    );
}

const GOOD: &str = "local p = profile.rect(0.2, 0.2)
part('a', extrude(p, vec3(0, 0, 0), vec3(2, 0, 0)))
part('b', extrude(p, vec3(0, 1, 0), vec3(2, 1, 0)))
";

fn script(dir: &Path, text: &str) -> PathBuf {
    let p = dir.join("s.lua");
    std::fs::write(&p, text).unwrap();
    p
}

#[test]
fn run_saves_a_new_project_and_leaves_the_input() {
    let d = tmp("run_ok");
    let (proj, _) = fixture(&d);
    let before = std::fs::read(&proj).unwrap();
    let sc = script(&d, GOOD);
    let out = d.join("new.ddc");
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    let v = json(&o);
    assert_eq!(v["created"], 2);
    assert!(v["hash"].is_string());
    assert_eq!(std::fs::read(&proj).unwrap(), before);
    let o = ddc(&["info", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(0));
    let total = |v: &Value| -> i64 {
        v["counts"].as_object().unwrap().values().filter_map(Value::as_i64).sum()
    };
    let old = json(&ddc(&["info", s(&proj), "--json"]));
    assert!(total(&json(&o)) > total(&old));
}

#[test]
fn run_script_error_has_line_and_column() {
    let d = tmp("run_err");
    let (proj, _) = fixture(&d);
    let sc = script(&d, "local p = profile.rect(0.2, 0.2)
local f = extrud(p, vec3(), vec3(1, 0, 0))
");
    let out = d.join("new.ddc");
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    let v = json(&o);
    assert_eq!(v["script_error"]["line"], 2);
    assert!(v["script_error"]["col"].as_u64().unwrap() >= 1);
    assert!(!out.exists(), "nothing is saved on a script error");
}

#[test]
fn run_stops_a_runaway_script() {
    let d = tmp("run_limit");
    let (proj, _) = fixture(&d);
    let sc = script(&d, "local x = 0
while true do
  x = x + 1
end
");
    let out = d.join("new.ddc");
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(json(&o)["script_error"]["kind"], "limit");
    assert!(!out.exists());
}

#[test]
fn run_limit_error_names_no_position_and_hints_once() {
    let d = tmp("run_limit_text");
    let (proj, _) = fixture(&d);
    let sc = script(
        &d,
        "while true do end
",
    );
    let out = d.join("new.ddc");
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out)]);
    assert_eq!(o.status.code(), Some(2));
    let t = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(t.contains("operations"), "{t}");
    assert!(!t.contains("line 1, col 1"), "{t}");
    assert_eq!(t.matches("make loops shorter").count(), 1, "{t}");

    let many = script(
        &d,
        "local p = profile.rect(0.2, 0.2)
for i = 1, 21000 do part('p'..i, extrude(p, vec3(0, 0, 0), vec3(1, 0, 0))) end
",
    );
    let o = ddc(&["run", s(&proj), s(&many), "--out", s(&out)]);
    let t = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(t.contains("--allow-many"), "{t}");
    assert!(!t.contains("ask the person"), "{t}");
}

#[test]
fn damaged_project_gets_a_plain_error() {
    let d = tmp("damaged");
    let (proj, _) = fixture(&d);
    let junk = d.join("junk.ddc");
    std::fs::write(
        &junk,
        b"this is not a database, just some text that is long enough",
    )
    .unwrap();
    let cut = d.join("cut.ddc");
    let b = std::fs::read(&proj).unwrap();
    std::fs::write(&cut, &b[..b.len() / 2]).unwrap();
    for f in [&junk, &cut] {
        let o = ddc(&["info", s(f)]);
        assert_eq!(o.status.code(), Some(2));
        let t = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(t.contains("damaged or not a .ddc project"), "{t}");
        assert!(!t.contains("not a database"), "{t}");
        assert!(!t.contains("panicked"), "{t}");
    }
}

#[test]
fn auto_sheets_makes_svg_work_without_sheets() {
    let d = tmp("autosheets");
    let (proj, _) = fixture(&d);
    let sv = d.join("p.svg");
    let o = ddc(&["open", s(&proj), "--export", "svg", s(&sv)]);
    assert_eq!(o.status.code(), Some(2), "no sheet without the flag");
    let o = ddc(&["open", s(&proj), "--export", "svg", s(&sv), "--auto-sheets"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let t = std::fs::read_to_string(&sv).unwrap();
    assert_eq!(
        roxmltree::Document::parse(&t)
            .unwrap()
            .root_element()
            .tag_name()
            .name(),
        "svg"
    );
    assert!(d.join("p-A-102.svg").is_file(), "one sheet per level");
}

#[test]
fn view_plan_writes_one_sheet_of_the_named_level() {
    let d = tmp("viewplan");
    let (proj, _) = fixture(&d);
    let sv = d.join("v.svg");
    let o = ddc(&["open", s(&proj), "--export", "svg", s(&sv), "--view", "plan:L1"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(sv.is_file());
    let extra = std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".svg")).count();
    assert_eq!(extra, 1, "one level, one file");
    let o = ddc(&["open", s(&proj), "--export", "svg", s(&d.join("w.svg")), "--view", "plan:Nowhere"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stdout).contains("L0, L1") || String::from_utf8_lossy(&o.stderr).contains("L0, L1"));
    let o = ddc(&["open", s(&proj), "--export", "svg", s(&d.join("x.svg")), "--view", "section:A"]);
    assert_ne!(o.status.code(), Some(0));
}

#[test]
fn auto_sheets_makes_pdf_work_and_glb_needs_no_sheets() {
    let d = tmp("autopdf");
    let (proj, _) = fixture(&d);
    let pdf = d.join("p.pdf");
    let o = ddc(&["open", s(&proj), "--export", "pdf", s(&pdf)]);
    assert_eq!(o.status.code(), Some(2), "no sheet without the flag");
    let o = ddc(&["open", s(&proj), "--export", "pdf", s(&pdf), "--auto-sheets"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));
    let glb = d.join("m.glb");
    let o = ddc(&["open", s(&proj), "--export", "glb", s(&glb)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(&std::fs::read(&glb).unwrap()[..4], b"glTF");
}

#[test]
fn dwg_export_writes_a_layout_per_sheet_and_its_log() {
    let d = tmp("autodwg");
    let (proj, _) = fixture(&d);
    let dwg = d.join("p.dwg");
    let o = ddc(&["open", s(&proj), "--export", "dwg", s(&dwg)]);
    assert_eq!(o.status.code(), Some(2), "no sheet without the flag");
    let o = ddc(&["open", s(&proj), "--export", "dwg", s(&dwg), "--auto-sheets", "--json"]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(o.status.code(), Some(0), "{out} {}", String::from_utf8_lossy(&o.stderr));
    assert!(out.contains("model space left empty: 2 sheets"), "{out}");
    let bytes = std::fs::read(&dwg).unwrap();
    assert!(bytes.starts_with(b"AC1015"));
    let (_, rep) = ddc_io::dwg::read_bytes_report(&bytes).unwrap();
    assert_eq!((rep.failed, rep.crc_mismatches), (0, 0), "{rep:?}");
    assert_eq!(rep.layouts.len(), 3, "Model and one layout per level: {:?}", rep.layouts);
    assert!(rep.layouts.iter().any(|l| l.starts_with("A-102")), "{:?}", rep.layouts);
}

#[cfg(feature = "ai")]
#[test]
fn tool_runs_a_catalog_tool_without_a_window() {
    let d = tmp("tool");
    let (proj, _) = fixture(&d);
    let o = ddc(&["tool", "no_such_tool", "{}", "--project", s(&proj)]);
    assert_eq!(o.status.code(), Some(2));
    let o = ddc(&["tool", "create_elements", "not json"]);
    assert_eq!(o.status.code(), Some(2), "bad arguments are refused");
    let out = d.join("tool_out.ddc");
    let args = r#"{"title":"Wall","cat":"wall","items":[{"a":[0,0],"b":[5,0]}]}"#;
    let o = ddc(&["tool", "create_elements", args, "--project", s(&proj), "--out", s(&out)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    assert!(out.is_file(), "the applied project is saved");
    let o = ddc(&["tool", "create_elements", args, "--project", s(&proj), "--out", s(&out)]);
    assert_eq!(o.status.code(), Some(2), "an existing output is kept");
}

fn text_of(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[cfg(feature = "ai")]
#[test]
fn tool_help_explains_the_filter_and_its_examples_are_valid() {
    let o = ddc(&["tool", "--help"]);
    assert_eq!(o.status.code(), Some(0));
    let h = text_of(&o);
    assert!(h.contains("category=wall") && h.contains("Element filter"), "{h}");
    let examples: Vec<&str> = h.lines().filter(|l| l.trim_start().starts_with("ddc tool ") && l.contains('\'')).collect();
    assert_eq!(examples.len(), 3, "{h}");
    for l in examples {
        let name = l.trim_start().split_whitespace().nth(2).unwrap();
        let (a, b) = (l.find('\'').unwrap(), l.rfind('\'').unwrap());
        let args: serde_json::Value = serde_json::from_str(&l[a + 1..b]).unwrap_or_else(|e| panic!("{l}: {e}"));
        let spec = ddc_ai::catalog::find(name).unwrap_or_else(|| panic!("{name} is not in the catalog"));
        ddc_ai::catalog::validate(spec, &args).unwrap_or_else(|e| panic!("{l}: {e}"));
    }
    let top = text_of(&ddc(&["--help"]));
    assert!(top.contains("ddc tool list") && top.contains("ddc tool show"), "{top}");
}

#[cfg(feature = "ai")]
#[test]
fn tool_list_comes_from_the_catalog() {
    let o = ddc(&["tool", "list", "--json"]);
    assert_eq!(o.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let tools = v["tools"].as_array().unwrap();
    assert!(tools.len() > 50, "{}", tools.len());
    for t in tools {
        let name = t["name"].as_str().unwrap();
        let spec = ddc_ai::catalog::find(name).unwrap_or_else(|| panic!("{name} is not in the catalog"));
        assert!(!t["summary"].as_str().unwrap().is_empty() && !t["summary"].as_str().unwrap().contains('\n'));
        assert_eq!(t["access"] == "read", spec.access == ddc_ai::catalog::Access::Read && spec.read_only(), "{name}");
    }
    let of = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap_or_else(|| panic!("{n} missing"))["access"].clone();
    assert_eq!(of("query_elements"), serde_json::json!("read"));
    assert_eq!(of("create_elements"), serde_json::json!("write"));
    let h = text_of(&ddc(&["tool", "list"]));
    let line = h.lines().find(|l| l.starts_with("query_elements")).unwrap();
    assert!(line.contains("read"), "{line}");
    assert!(h.lines().any(|l| l.starts_with("create_elements") && l.contains("write")), "{h}");
}

#[cfg(feature = "ai")]
#[test]
fn tool_show_prints_the_argument_schema() {
    let h = text_of(&ddc(&["tool", "show", "query_elements"]));
    assert!(h.contains("filter (string, required)") && h.contains("level="), "{h}");
    let o = ddc(&["tool", "show", "query_elements", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let spec = ddc_ai::catalog::find("query_elements").unwrap();
    assert_eq!(v["input_schema"], (spec.input)().to_json());
    let o = ddc(&["tool", "show", "query_element"]);
    assert_eq!(o.status.code(), Some(2));
    let t = text_of(&o);
    assert!(t.contains("did you mean query_elements") && t.contains("create_elements"), "{t}");
}

#[cfg(feature = "ai")]
#[test]
fn tool_errors_name_the_valid_tools_and_fields() {
    let o = ddc(&["tool", "query_element", r#"{"filter":"wall"}"#]);
    assert_eq!(o.status.code(), Some(2));
    let t = text_of(&o);
    assert!(t.contains("unknown tool: query_element") && t.contains("did you mean query_elements") && t.contains("the tools are:"), "{t}");
    // no project needed: the arguments are checked before one is opened
    let o = ddc(&["tool", "query_elements", r#"{"fliter":"wall"}"#]);
    assert_eq!(o.status.code(), Some(2));
    let t = text_of(&o);
    assert!(t.contains("filter") && t.contains("fields:") && t.contains("ddc tool show query_elements"), "{t}");
    let o = ddc(&["tool", "query_elements", "{}"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text_of(&o).contains("args.filter: required") && text_of(&o).contains("fields: color, fields, filter, limit"), "{}", text_of(&o));
}

#[test]
fn run_refuses_to_overwrite_the_input() {
    let d = tmp("run_same");
    let (proj, _) = fixture(&d);
    let sc = script(&d, GOOD);
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&proj), "--json"]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn run_needs_out() {
    let o = ddc(&["run", "a.ddc", "s.lua"]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn run_on_a_broken_ifc_fails_cleanly_with_json() {
    let d = tmp("run_broken");
    let bad = d.join("bad.ifc");
    std::fs::write(&bad, b"ISO-10303-21;\nDATA;\n#1=IFCWALL(((\n").unwrap();
    let sc = script(&d, GOOD);
    let out = d.join("new.ddc");
    let o = ddc(&["run", s(&bad), s(&sc), "--out", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(json(&o)["exit"], 2);
}

#[test]
fn batch_refuses_to_overwrite_the_jobs_file() {
    let d = tmp("batch_jobs");
    let (proj, _) = fixture(&d);
    let jobs = d.join("jobs.json");
    let text = format!(
        r#"{{"jobs":[{{"file":{:?},"export":[{{"format":"csv","out":"jobs.json"}}]}}]}}"#,
        s(&proj)
    );
    std::fs::write(&jobs, &text).unwrap();
    let o = ddc(&["batch", s(&jobs), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(std::fs::read_to_string(&jobs).unwrap(), text);
}

#[test]
fn batch_refuses_two_exports_to_one_file() {
    let d = tmp("batch_dup");
    let (proj, _) = fixture(&d);
    let jobs = d.join("jobs.json");
    let text = format!(
        r#"{{"jobs":[{{"file":{p:?},"export":[{{"format":"csv","out":"a.csv"}}]}},{{"file":{p:?},"export":[{{"format":"csv","out":"a.csv"}}]}}]}}"#,
        p = s(&proj)
    );
    std::fs::write(&jobs, text).unwrap();
    let o = ddc(&["batch", s(&jobs), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(json(&o)["error"].as_str().unwrap().contains("same file"));
    assert!(!d.join("a.csv").exists());
}

#[cfg(unix)]
#[test]
fn a_non_utf8_file_name_does_not_panic() {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::OsStr::from_bytes(b"/tmp/\xff\xfe.ddc");
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
        .arg("info")
        .arg(name)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
}

#[cfg(windows)]
#[test]
fn a_non_utf16_file_name_does_not_panic() {
    use std::os::windows::ffi::OsStringExt;
    let name = std::ffi::OsString::from_wide(&[0x61, 0xD800, 0x2E, 0x69, 0x66, 0x63]);
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
        .arg("info")
        .arg(name)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn open_refuses_two_exports_to_one_file_even_with_other_case() {
    let d = tmp("open_dup");
    let (proj, _) = fixture(&d);
    let a = d.join("o.csv");
    let b = d.join("O.CSV");
    let o = ddc(&[
        "open", s(&proj), "--export", "csv", s(&a), "--export", "xlsx", s(&b), "--json",
    ]);
    assert_eq!(o.status.code(), Some(2));
    assert!(json(&o)["error"].as_str().unwrap().contains("same file"));
    assert!(!a.exists() && !b.exists());
    let o = ddc(&[
        "open", s(&proj), "--export", "csv", s(&a), "--export", "xlsx", s(&a), "--json",
    ]);
    assert_eq!(o.status.code(), Some(2));
    assert!(!a.exists());
}

#[test]
fn new_writes_an_empty_project_and_keeps_an_existing_file() {
    let d = tmp("new");
    let out = d.join("empty.ddc");
    let o = ddc(&["new", s(&out), "--levels", "3", "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    let v = json(&ddc(&["info", s(&out), "--json"]));
    let lv = v["levels"].as_array().unwrap();
    assert_eq!(lv.len(), 3, "{v}");
    assert_eq!(lv[0]["name"], "Level 1");
    assert_eq!(lv[2]["elevation"], 6.0);
    assert_eq!(v["counts"]["wall_type"], 3, "{v}");
    // an existing file is kept unless --force
    let before = std::fs::read(&out).unwrap();
    assert_eq!(ddc(&["new", s(&out)]).status.code(), Some(2));
    assert_eq!(std::fs::read(&out).unwrap(), before);
    assert_eq!(ddc(&["new", s(&out), "--force"]).status.code(), Some(0));
    assert_eq!(json(&ddc(&["info", s(&out), "--json"]))["levels"].as_array().unwrap().len(), 1);
    // an empty IFC to start from in other tools
    let ifc = d.join("empty.ifc");
    assert_eq!(ddc(&["new", s(&ifc), "--levels", "2"]).status.code(), Some(0));
    assert_eq!(json(&ddc(&["info", s(&ifc), "--json"]))["levels"].as_array().unwrap().len(), 2);
    for bad in [&["new"][..], &["new", "a.ddc", "--levels", "0"], &["new", "a.ddc", "b.ddc"]] {
        assert_eq!(ddc(bad).status.code(), Some(2), "{bad:?}");
    }
}

#[test]
fn new_project_sizes_cables_by_iec() {
    let out = tmp("new_iec").join("empty.ddc");
    assert_eq!(ddc(&["new", s(&out)]).status.code(), Some(0));
    let m = Model::open(s(&out)).unwrap();
    assert_eq!(m.elec_standard().unwrap(), ddc_model::Standard::Iec);
}

#[test]
fn run_new_needs_no_project() {
    let d = tmp("run_new");
    let sc = script(&d, GOOD);
    let out = d.join("fresh.ddc");
    let o = ddc(&["run", "--new", s(&sc), "--out", s(&out), "--levels", "2", "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    assert_eq!(json(&o)["created"], 2);
    let v = json(&ddc(&["info", s(&out), "--json"]));
    assert_eq!(v["levels"].as_array().unwrap().len(), 2, "{v}");
    let (proj, _) = fixture(&d);
    // a project and --new together, or --levels on an existing project, are usage errors
    assert_eq!(ddc(&["run", "--new", s(&proj), s(&sc), "--out", s(&out)]).status.code(), Some(2));
    assert_eq!(ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--levels", "2"]).status.code(), Some(2));
}

#[test]
fn every_example_script_runs_on_a_new_project() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("lua") {
            continue;
        }
        let d = tmp(&format!("example_{n}"));
        let out = d.join("out.ddc");
        let o = ddc(&["run", "--new", s(&p), "--out", s(&out), "--json"]);
        assert_eq!(o.status.code(), Some(0), "{}: {}", p.display(), String::from_utf8_lossy(&o.stdout));
        let v = json(&o);
        assert!(v["created"].as_u64().unwrap() >= 20, "{}: {v}", p.display());
        let audit = v["log"].as_array().unwrap().iter().filter_map(Value::as_str).find(|l| l.starts_with("audit:"));
        assert!(
            audit.is_some_and(|a| a.contains(" 0 duplicates, 0 clashes, 0 floating groups")),
            "{}: {audit:?}",
            p.display()
        );
        n += 1;
    }
    assert!(n >= 2, "examples/ holds {n} scripts");
}

#[test]
fn run_without_level_lands_on_the_ground_level() {
    let d = tmp("run_ground");
    let mut m = Model::open(":memory:").unwrap();
    let base = m.add_level("Basement", -2.4).unwrap();
    let ground = m.add_level("Ground", 0.0).unwrap();
    assert_ne!(base, ground);
    let proj = d.join("p.ddc");
    m.save_project_to(&proj, &mut |_, _| Ok(())).unwrap();
    let sc = script(&d, GOOD);
    let out = d.join("o.ddc");
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stdout));
    let v = json(&o);
    let warned = v["steps"].as_array().unwrap().iter().any(|s| !s["warnings"].as_array().unwrap().is_empty());
    assert!(!warned, "{v}");
    let m2 = Model::open(s(&out)).unwrap();
    let solids = m2.solids(None).unwrap();
    assert!(!solids.is_empty());
    assert!(solids.iter().all(|(_, sd)| sd.level == ground), "solids not on the ground level");

    // no level at 0: the nearest one is used and the run says so
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("Low", -2.4).unwrap();
    m.add_level("Up", 3.0).unwrap();
    let proj = d.join("q.ddc");
    m.save_project_to(&proj, &mut |_, _| Ok(())).unwrap();
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--force", "--json"]);
    let v = json(&o);
    let w = v["steps"].to_string();
    assert!(w.contains("no level at elevation 0"), "{w}");
}

/// GlobalIds of rooted entities (22 characters, first attribute) in file order.
fn global_ids(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (_, rest) = l.split_once('=')?;
            let (class, args) = rest.trim().split_once("('")?;
            let (g, _) = args.split_once('\'')?;
            (g.len() == 22 && class.starts_with("IFC")).then(|| (class.into(), g.into()))
        })
        .collect()
}

/// The same file with every GlobalId changed to one the exporter would not generate.
fn foreign_ids(text: &str) -> String {
    let mut out = text.to_string();
    for (_, g) in global_ids(text) {
        let rev: String = g[1..].chars().rev().collect();
        out = out.replace(&format!("'{g}'"), &format!("'{}{rev}'", &g[..1]));
    }
    out
}

#[test]
fn open_ifc_keeps_global_ids() {
    let d = tmp("guid_keep");
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let wt = m
        .add_wall_type("W200", &[LayerSpec { material: "masonry".into(), thickness: 0.2 }])
        .unwrap();
    let st = m
        .add_slab_type("S250", &[LayerSpec { material: "concrete".into(), thickness: 0.25 }])
        .unwrap();
    let p = [(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)];
    for k in 0..4 {
        let w = m
            .add_wall(&WallSpec {
                a: p[k],
                b: p[(k + 1) % 4],
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        if k == 0 {
            let o = ddc_model::OpeningSpec {
                along: 1.0,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            };
            m.add_opening(w, &o).unwrap();
        }
    }
    m.add_slab(&ddc_model::SlabSpec {
        level: lv,
        slab_type: st,
        offset: 0.0,
        outer: p.to_vec(),
        holes: vec![],
    })
    .unwrap();
    for (fmt, schema) in [("ifc4", ddc_io::ifc::IfcSchema::Ifc4), ("ifc2x3", ddc_io::ifc::IfcSchema::Ifc2x3)] {
        let o = ddc_io::ifc::IfcOptions { schema, ..Default::default() };
        let (text, _) = ddc_io::ifc::export_ifc_with(&m, &o).unwrap();
        let src = d.join(format!("in_{fmt}.ifc"));
        std::fs::write(&src, foreign_ids(&text)).unwrap();
        let out = d.join(format!("out_{fmt}.ifc"));
        let r = ddc(&["open", s(&src), "--export", fmt, s(&out)]);
        assert_eq!(r.status.code(), Some(0), "{}", String::from_utf8_lossy(&r.stdout));
        let want = global_ids(&std::fs::read_to_string(&src).unwrap());
        let got = global_ids(&std::fs::read_to_string(&out).unwrap());
        let skip = |c: &str| c.starts_with("IFCREL") || c.starts_with("IFCPROPERTY") || c.ends_with("TYPE") || c.ends_with("STYLE") || c.starts_with("IFCELEMENTQUANTITY");
        let lost: Vec<_> = want.iter().filter(|w| !skip(&w.0) && !got.contains(w)).collect();
        assert!(lost.is_empty(), "{fmt}: GlobalIds lost: {lost:?}");
        assert!(want.iter().any(|w| w.0 == "IFCPROJECT"), "{fmt}: no project");
    }
}

/// 150 identical octagonal columns at different places: the model's repeated members.
fn repeated_fixture(dir: &Path) -> (PathBuf, usize, f64) {
    use ddc_geom::arc::BulgeRing;
    use ddc_geom::gsolid::{Form, Frame, Section};
    use ddc_geom::math::{v2, v3};
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let octagon = BulgeRing {
        pts: (0..8)
            .map(|k| v2(0.2 * (k as f64 * std::f64::consts::FRAC_PI_4).cos(), 0.2 * (k as f64 * std::f64::consts::FRAC_PI_4).sin()))
            .collect(),
        bulges: vec![0.0; 8],
    };
    let mut vol = 0.0;
    for i in 0..150 {
        let mut frame = Frame::default();
        frame.o = v3(3.0 * (i % 15) as f64, 3.0 * (i / 15) as f64, 0.0);
        let id = m
            .add_solid(&ddc_model::SolidSpec {
                level: lv,
                name: format!("c{i}"),
                void: false,
                material: String::new(),
                frame,
                form: Form::Extrusion {
                    profile: Section { outer: octagon.clone(), holes: vec![] },
                    start: 0.0,
                    end: 3.0,
                },
                ifc: None,
            })
            .unwrap();
        vol += m.solid_quantities(id).unwrap().unwrap().volume;
    }
    let p = dir.join("repeated.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    (p, 150, vol)
}

#[test]
fn step_is_at_most_five_times_the_ifc_of_a_model_of_repeated_members() {
    let d = tmp("step-size");
    let (src, n, vol) = repeated_fixture(&d);
    let (st, ifc) = (d.join("r.step"), d.join("r.ifc"));
    let o = ddc(&["open", s(&src), "--export", "step", s(&st), "--export", "ifc", s(&ifc), "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let (a, b) = (std::fs::metadata(&st).unwrap().len(), std::fs::metadata(&ifc).unwrap().len());
    assert!(a <= 5 * b, "STEP {a} bytes, IFC {b} bytes: {:.1} times", a as f64 / b as f64);
    // the geometry is untouched: every part, ten faces each, the same volume
    let text = std::fs::read_to_string(&st).unwrap();
    let (doc, warns) = ddc_io::step::read_exact(text.as_bytes()).unwrap();
    assert!(warns.is_empty(), "{warns:?}");
    assert_eq!(doc.parts.len(), n);
    assert!(doc.parts.iter().all(|p| p.body.faces.len() == 10));
    let got: f64 = doc.parts.iter().map(|p| ddc_io::exact::volume(&p.body).unwrap()).sum();
    assert!((got - vol).abs() <= 1e-6 * vol, "{got} vs {vol}");
}

#[test]
fn run_error_keeps_prints_and_names_the_file() {
    let d = tmp("run_err_log");
    let (proj, _) = fixture(&d);
    let sc = script(&d, "print('before')\nlocal f = extrude(1, 2, 3)\n");
    let out = d.join("new.ddc");
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(2));
    let v = json(&o);
    assert_eq!(v["log"][0], "before", "{v}");
    assert!(v["script_error"]["file"].as_str().unwrap().ends_with("s.lua"), "{v}");
    assert!(v["script_error"]["message"].as_str().unwrap().contains("to 'extrude'"), "{v}");
    let steps = v["steps"].to_string();
    assert!(steps.contains("s.lua, line 2"), "{steps}");
}

#[test]
fn run_rejected_by_the_model_names_the_script_line_in_words() {
    let d = tmp("run_reject");
    let (proj, _) = fixture(&d);
    let sc = script(
        &d,
        "local ok = profile.rect(0.2, 0.2)\npart('a', extrude(ok, vec3(0, 0, 0), vec3(2, 0, 0)))\n\
         local flat = {{0, 0}, {1, 0}, {2, 0}}\npart('b', extrude(flat, vec3(0, 1, 0), vec3(2, 1, 0)))\n",
    );
    let out = d.join("new.ddc");
    let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--json"]);
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stdout));
    let steps = json(&o)["steps"].to_string();
    assert!(steps.contains("line 4"), "{steps}");
    assert!(steps.contains("no area") && !steps.contains("ZeroArea"), "{steps}");
}

#[test]
fn run_reads_a_script_saved_with_a_bom_or_as_utf16() {
    let d = tmp("run_bom");
    let (proj, _) = fixture(&d);
    let utf8: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(GOOD.bytes()).collect();
    let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain(GOOD.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    for (name, bytes) in [("bom.lua", utf8), ("u16.lua", utf16)] {
        let sc = d.join(name);
        std::fs::write(&sc, bytes).unwrap();
        let out = d.join(format!("{name}.ddc"));
        let o = ddc(&["run", s(&proj), s(&sc), "--out", s(&out), "--json"]);
        assert_eq!(o.status.code(), Some(0), "{name}: {}", String::from_utf8_lossy(&o.stdout));
        assert_eq!(json(&o)["created"], 2);
    }
}

#[test]
fn a_project_saved_for_an_earlier_release_has_its_format() {
    let d = tmp("for_release");
    let (proj, _) = fixture(&d);
    let out = d.join("for16.ddc");
    let o = ddc(&["open", s(&proj), "--export", "ddc:1.6", s(&out)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    // opening it here migrates it from format 57, the format of 1.6, and keeps a backup of it
    let m = Model::open(s(&out)).unwrap();
    assert_eq!(m.schema_version().unwrap(), ddc_model::SCHEMA_VERSION);
    let backups = std::fs::read_dir(&d)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("for16.ddc.bak-v57"))
        .count();
    assert_eq!(backups, 1, "the copy was written in format 57");
    let o = ddc(&["open", s(&proj), "--export", "ddc", s(&d.join("x.ddc"))]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("ddc:1.6"), "{}", String::from_utf8_lossy(&o.stderr));
    let o = ddc(&["open", s(&proj), "--export", "ddc:1.4", s(&d.join("y.ddc"))]);
    assert_eq!(o.status.code(), Some(2));
}

/// Every command reports a failure as `error: <what>: <message>`, a line CI can split.
#[test]
fn every_failure_reads_error_what_message() {
    let d = tmp("msg_style");
    std::fs::write(d.join("notes.txt"), "x").unwrap();
    let none = d.join("none.ifc");
    let txt = d.join("notes.txt");
    let out = d.join("taken.ddc");
    std::fs::write(&out, "x").unwrap();
    let (jobs, lua) = (d.join("none.json"), d.join("none.lua"));
    let o_ddc = d.join("o.ddc");
    // every subcommand, and a bad command line, with an input it cannot use
    let runs: Vec<Vec<&str>> = vec![
        vec!["open", s(&none), "--export", "csv", "o.csv"],
        vec!["info", s(&none)],
        vec!["info", s(&txt)],
        vec!["new", s(&out)],
        vec!["batch", s(&jobs)],
        vec!["run", s(&none), s(&lua), "--out", s(&o_ddc)],
        vec!["tool", "show", "no_such_tool"],
        vec!["ai", "x", "--profile", "no_such_profile_ddc_test"],
        vec!["ai-profile", "frobnicate"],
        vec!["bogus"],
    ];
    for a in &runs {
        let o = ddc(a);
        assert_eq!(o.status.code(), Some(2), "{a:?}");
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        let lines: Vec<&str> = text.lines().map(str::trim_start).collect();
        let errs: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with("error") || lines[i].starts_with("FAIL")).collect();
        assert!(!errs.is_empty(), "{a:?}: no error line in {text}");
        for i in errs {
            let l = lines[i];
            let what = l.strip_prefix("error: ").and_then(|r| r.split_once(": ")).map(|(w, _)| w);
            assert!(what.is_some_and(|w| !w.is_empty() && !w.contains(' ')), "{a:?}: {l}");
            let hint = lines.get(i + 1).and_then(|h| h.strip_prefix("hint: "));
            assert!(hint.is_some_and(|h| !h.trim().is_empty()), "{a:?}: no hint after {l} in {text}");
        }
    }
    let text = String::from_utf8_lossy(&ddc(&["info", s(&txt)]).stderr).to_string();
    assert!(text.contains(".ifc") && text.contains(".ddc"), "the readable formats are named: {text}");
}

#[test]
fn every_command_help_is_its_own_text() {
    let cmds = ["open", "info", "batch", "new", "run", "material", "site", "tool", "ai", "ai-profile"];
    let all = String::from_utf8_lossy(&ddc(&["--help"]).stdout).to_string();
    let mut seen: Vec<String> = vec![];
    for c in cmds {
        for flag in ["--help", "-h"] {
            let o = ddc(&[c, flag]);
            let t = String::from_utf8_lossy(&o.stdout).to_string();
            assert_eq!(o.status.code(), Some(0), "{c} {flag}: {t}{}", String::from_utf8_lossy(&o.stderr));
            assert!(t.contains(&format!("ddc {c}")), "{c} {flag} does not name its command: {t}");
            assert_ne!(t.trim(), all.trim(), "{c} {flag} prints the whole help");
            for other in cmds.iter().filter(|o| **o != c && !o.starts_with(c) && !c.starts_with(**o)) {
                assert!(!t.contains(&format!("  ddc {other} ")), "{c} {flag} shows the help of {other}: {t}");
            }
        }
        let t = String::from_utf8_lossy(&ddc(&[c, "--help"]).stdout).to_string();
        assert!(!seen.contains(&t), "{c} --help is the same text as another command");
        seen.push(t);
    }
}

#[test]
fn material_pictures_are_set_and_listed_without_the_window() {
    let d = tmp("material");
    let (ddc_file, _) = fixture(&d);
    let tone = d.join("tone.png");
    // the model judges the header alone
    std::fs::write(&tone, [&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A][..], &[1; 16]].concat()).unwrap();
    let out = d.join("out.ddc");
    let o = ddc(&["material", s(&ddc_file), "masonry", "--out", s(&out), "--texture", "builtin:brick", "--size", "0.6", "--tone", s(&tone), "--tone-size", "1500"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let listed = String::from_utf8_lossy(&ddc(&["material", s(&out)]).stdout).to_string();
    assert!(listed.contains("masonry: builtin:brick, size 0.6 m") && listed.contains("tone every 1500 m"), "{listed}");
    let bad = d.join("bad.ddc");
    let o = ddc(&["material", s(&ddc_file), "masonry", "--out", s(&bad), "--texture", "builtin:brick", "--tone-size", "5000"]);
    assert_ne!(o.status.code(), Some(0));
    assert!(!bad.exists(), "a refused change still wrote a file");
    assert_ne!(ddc(&["material", s(&ddc_file), "--tone-size", "5"]).status.code(), Some(0), "no name");
    let _ = std::fs::remove_dir_all(&d);
}

/// The binary's own path to every sheet file: a placed schedule must arrive with its rows, and a
/// "components" key that names no level (projects made before keys did) lists all levels.
#[cfg(feature = "ai")]
#[test]
fn sheet_files_of_the_binary_carry_the_rows_of_a_placed_schedule() {
    use ddc_io::attach::{extract, Kind};
    let d = tmp("sheet-tables");
    let mut m = Model::open(":memory:").unwrap();
    let ground = m.add_level("L0", 0.0).unwrap();
    let upper = m.add_level("L1", 3.0).unwrap();
    for (name, level) in [("LowUnit", ground), ("TallUnit", upper)] {
        let def = format!(
            "family {name}\ncategory furniture\nhost none\ntype \"P\"\n\
             extrude Body rect(-200mm, -200mm, 200mm, 200mm) z(0mm, 400mm)\n"
        );
        let fam = m.load_family(&def).unwrap();
        let ct = m.comp_types(fam).unwrap()[0].0;
        m.add_component(&ddc_model::CompSpec::at(level, ct, 1.0, 1.0)).unwrap();
    }
    let sheet = m.add_sheet(&ddc_model::SheetDef::new("A-901", "Furniture")).unwrap();
    let place = ddc_model::SchedulePlace { sheet, schedule: "components".into(), pos: (20.0, 250.0) };
    m.add_schedule_place(&place).unwrap();
    let project = d.join("p.ddc");
    m.save_project_to(&project, &mut |_, _| Ok(())).unwrap();
    let (pdf, svg, dwg) = (d.join("a.pdf"), d.join("a.svg"), d.join("a.dwg"));
    let o = ddc(&["open", s(&project), "--export", "pdf", s(&pdf), "--export", "svg", s(&svg), "--export", "dwg", s(&dwg)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));

    let in_pdf = extract(Kind::Pdf, &std::fs::read(&pdf).unwrap()).unwrap().pages.join("\n");
    let in_svg = std::fs::read_to_string(&svg).unwrap();
    let doc = ddc_io::dwg::read_bytes(&std::fs::read(&dwg).unwrap()).unwrap();
    let in_dwg: Vec<String> = doc
        .blocks
        .iter()
        .flat_map(|b| &b.entities)
        .chain(&doc.entities)
        .filter_map(|e| match e {
            ddc_io::dxf::Entity::Text(t) => Some(ddc_io::dxf::text::decode_unicode(&t.text)),
            _ => None,
        })
        .collect();
    let in_dwg = in_dwg.join("\n");
    for (file, text) in [("pdf", &in_pdf), ("svg", &in_svg), ("dwg", &in_dwg)] {
        for row in ["LowUnit", "TallUnit"] {
            assert!(text.contains(row), "{file}: no row of {row} in {text}");
        }
    }
    let _ = std::fs::remove_dir_all(d);
}

/// A project saved before views and placements carried levels: a Components view with none,
/// placed by its bare key, its elements above the first level.
#[cfg(feature = "ai")]
#[test]
fn an_old_saved_components_view_prints_the_elements_of_an_upper_level() {
    use ddc_io::attach::{extract, Kind};
    let d = tmp("old-view");
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L0", 0.0).unwrap();
    let upper = m.add_level("L1", 3.0).unwrap();
    let def = "family TallUnit\ncategory furniture\nhost none\ntype \"P\"\n\
               extrude Body rect(-200mm, -200mm, 200mm, 200mm) z(0mm, 400mm)\n";
    let fam = m.load_family(def).unwrap();
    let ct = m.comp_types(fam).unwrap()[0].0;
    m.add_component(&ddc_model::CompSpec::at(upper, ct, 1.0, 1.0)).unwrap();
    let views = r#"{"v":1,"schedules":[{"id":1,"name":"Furniture","cats":["components"],"columns":[{"col":"family"}]}]}"#;
    m.set_schedule_defs(views).unwrap();
    let sheet = m.add_sheet(&ddc_model::SheetDef::new("A-901", "Furniture")).unwrap();
    let place = ddc_model::SchedulePlace { sheet, schedule: "sched:1".into(), pos: (20.0, 250.0) };
    m.add_schedule_place(&place).unwrap();
    let project = d.join("old.ddc");
    m.save_project_to(&project, &mut |_, _| Ok(())).unwrap();
    let pdf = d.join("old.pdf");
    let o = ddc(&["open", s(&project), "--export", "pdf", s(&pdf)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let text = extract(Kind::Pdf, &std::fs::read(&pdf).unwrap()).unwrap().pages.join("\n");
    assert!(text.contains("TallUnit"), "no row of the upper level in {text}");
    let _ = std::fs::remove_dir_all(d);
}

/// An old project's bare "walls": the binary writes the rows the app shows, whatever level the
/// person opens there.
#[cfg(feature = "ai")]
#[test]
fn the_app_and_the_binary_list_the_same_level_for_a_bare_key() {
    let d = tmp("bare-level");
    let mut m = Model::open(":memory:").unwrap();
    let levels = [("L0", -3.0), ("L1", 0.0), ("L2", 3.0)].map(|(n, z)| m.add_level(n, z).unwrap());
    // a basement, the ground floor and one above: the project opens on the ground floor
    for (level, kind) in levels.into_iter().zip(["CellarKind", "GroundKind", "UpperKind"]) {
        let wt = m.add_wall_type(kind, &[LayerSpec { material: "masonry".into(), thickness: 0.2 }]).unwrap();
        let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        m.add_wall(&w).unwrap();
    }
    let sheet = m.add_sheet(&ddc_model::SheetDef::new("A-601", "Walls")).unwrap();
    let place = ddc_model::SchedulePlace { sheet, schedule: "walls".into(), pos: (20.0, 250.0) };
    m.add_schedule_place(&place).unwrap();
    let project = d.join("old.ddc");
    m.save_project_to(&project, &mut |_, _| Ok(())).unwrap();
    let svg = d.join("old.svg");
    let o = ddc(&["open", s(&project), "--export", "svg", s(&svg)]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let written = std::fs::read_to_string(&svg).unwrap();

    let copy = Model::open(s(&project)).unwrap();
    let ed = ddc_app::editor::Editor::over(copy).unwrap();
    let shown = ddc_app::sheet_view::schedule_table(&ed, "walls").unwrap();
    let cells = shown.rows.concat().join(" ");
    for (kind, here) in [("CellarKind", false), ("GroundKind", true), ("UpperKind", false)] {
        assert_eq!(cells.contains(kind), here, "app: {cells}");
        assert_eq!(written.contains(kind), here, "ddc: {kind}");
    }
    let _ = std::fs::remove_dir_all(d);
}
