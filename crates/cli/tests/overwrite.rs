// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An output file that already exists is kept unless --force (or --overwrite) is given.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::{LayerSpec, Model, WallSpec};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-ow-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn project(dir: &Path) -> PathBuf {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L0", 0.0).unwrap();
    let p = dir.join("in.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    p
}

fn ddc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(args).arg("--quiet").output().unwrap()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[test]
fn open_keeps_an_existing_export_unless_forced() {
    let d = tmp("open");
    let p = project(&d);
    let out = d.join("out.csv");
    std::fs::write(&out, "precious").unwrap();
    let o = ddc(&["open", s(&p), "--export", "csv", s(&out)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("--force"), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "precious");
    for flag in ["--force", "--overwrite"] {
        std::fs::write(&out, "precious").unwrap();
        let o = ddc(&["open", s(&p), "--export", "csv", s(&out), flag]);
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        assert_ne!(std::fs::read_to_string(&out).unwrap(), "precious");
    }
}

#[test]
fn obj_companion_mtl_is_protected_too() {
    let d = tmp("mtl");
    let p = project(&d);
    let out = d.join("m.obj");
    std::fs::write(d.join("m.mtl"), "precious").unwrap();
    let o = ddc(&["open", s(&p), "--export", "obj", s(&out)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(!out.exists(), "nothing is written when a companion would be replaced");
    assert_eq!(std::fs::read_to_string(d.join("m.mtl")).unwrap(), "precious");
}

#[test]
fn batch_and_run_keep_existing_outputs_unless_forced() {
    let d = tmp("batch");
    let p = project(&d);
    let out = d.join("b.csv");
    std::fs::write(&out, "precious").unwrap();
    let jobs = d.join("jobs.json");
    let j = format!(r#"{{"jobs":[{{"file":{:?},"export":[{{"format":"csv","out":{:?}}}]}}]}}"#, s(&p), s(&out));
    std::fs::write(&jobs, j).unwrap();
    let o = ddc(&["batch", s(&jobs)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "precious");
    let o = ddc(&["batch", s(&jobs), "--force"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));

    let script = d.join("s.lua");
    std::fs::write(&script, "local p = profile.rect(0.2, 0.2)\npart('a', extrude(p, vec3(0, 0, 0), vec3(2, 0, 0)))\n").unwrap();
    let keep = d.join("keep.ddc");
    std::fs::write(&keep, "precious").unwrap();
    let o = ddc(&["run", s(&p), s(&script), "--out", s(&keep)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(&keep).unwrap(), "precious");
    let o = ddc(&["run", s(&p), s(&script), "--out", s(&keep), "--force"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

#[test]
fn an_obj_with_a_space_in_its_name_names_the_mtl_that_is_written() {
    let d = tmp("mtl-space");
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let layers = [LayerSpec { material: "masonry".into(), thickness: 0.2 }];
    let wall_type = m.add_wall_type("W200", &layers).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (4.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    m.add_wall(&w).unwrap();
    let p = d.join("in.ddc");
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    let out = d.join("my house.obj");
    std::fs::write(d.join("my_house.mtl"), "precious").unwrap();
    let o = ddc(&["open", s(&p), "--export", "obj", s(&out)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(d.join("my_house.mtl")).unwrap(), "precious");
    // --force replaces the OBJ; an MTL the old OBJ did not name stays, also the second time
    for _ in 0..2 {
        let o = ddc(&["open", s(&p), "--export", "obj", s(&out), "--force"]);
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        let obj = std::fs::read_to_string(&out).unwrap();
        let named = obj.lines().find_map(|l| l.strip_prefix("mtllib ")).unwrap().to_string();
        assert_eq!(named, "my_house_2.mtl");
        assert!(std::fs::read_to_string(d.join(named)).unwrap().contains("newmtl"));
        assert_eq!(std::fs::read_to_string(d.join("my_house.mtl")).unwrap(), "precious");
    }
    assert!(!d.join("my_house_3.mtl").exists());
}
