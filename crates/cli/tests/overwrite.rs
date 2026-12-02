// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An output file that already exists is kept unless --force (or --overwrite) is given.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::Model;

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
    Command::new(env!("CARGO_BIN_EXE_ddc"))
        .args(args)
        .arg("--quiet")
        .output()
        .unwrap()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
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
    assert!(
        !out.exists(),
        "nothing is written when a companion would be replaced"
    );
    assert_eq!(
        std::fs::read_to_string(d.join("m.mtl")).unwrap(),
        "precious"
    );
}

#[test]
fn batch_and_run_keep_existing_outputs_unless_forced() {
    let d = tmp("batch");
    let p = project(&d);
    let out = d.join("b.csv");
    std::fs::write(&out, "precious").unwrap();
    let jobs = d.join("jobs.json");
    let j = format!(
        r#"{{"jobs":[{{"file":{:?},"export":[{{"format":"csv","out":{:?}}}]}}]}}"#,
        s(&p),
        s(&out)
    );
    std::fs::write(&jobs, j).unwrap();
    let o = ddc(&["batch", s(&jobs)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "precious");
    let o = ddc(&["batch", s(&jobs), "--force"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));

    let script = d.join("s.lua");
    std::fs::write(
        &script,
        "local p = profile.rect(0.2, 0.2)\npart('a', extrude(p, vec3(0, 0, 0), vec3(2, 0, 0)))\n",
    )
    .unwrap();
    let keep = d.join("keep.ddc");
    std::fs::write(&keep, "precious").unwrap();
    let o = ddc(&["run", s(&p), s(&script), "--out", s(&keep)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(&keep).unwrap(), "precious");
    let o = ddc(&["run", s(&p), s(&script), "--out", s(&keep), "--force"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}
