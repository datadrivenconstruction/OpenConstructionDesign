// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc deliver`: the result folder holds one project and the exports asked for, nothing else.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).env_remove("DDC_APP").output().unwrap();
    (format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), o.status.code().unwrap_or(-1))
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc_deliver_t_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn listing(d: &Path) -> BTreeSet<String> {
    std::fs::read_dir(d).map(|r| r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

/// Two levels and four walls: something for the pictures to show.
fn walled(d: &Path, out: &str) {
    let script = d.join("walls.lua");
    let walls = "wall{a = vec3(0, 0, 0), b = vec3(5, 0, 0), height = 3}\nwall{a = vec3(5, 0, 0), b = vec3(5, 4, 0), height = 3}\n";
    std::fs::write(&script, walls).unwrap();
    let (o, c) = ddc(&["run", "--new", &script.to_string_lossy(), "--out", out, "--levels", "2"]);
    assert_eq!(c, 0, "{o}");
    std::fs::remove_file(script).unwrap();
}

#[test]
fn one_project_and_the_named_exports_and_nothing_else() {
    let d = tmp("one");
    let work = d.join("work build 3.ddc").to_string_lossy().into_owned();
    walled(&d, &work);
    let to = d.join("result");
    let to_s = to.to_string_lossy().into_owned();
    let (o, c) = ddc(&["deliver", &work, "--to", &to_s, "--name", "house", "--export", "ifc", "--export", "pdf"]);
    assert_eq!(c, 0, "{o}");
    let want: BTreeSet<String> = ["house.ddc", "house.ifc", "house.pdf"].iter().map(|s| s.to_string()).collect();
    assert_eq!(listing(&to), want);
    let last = o.lines().rfind(|l| !l.trim().is_empty()).unwrap();
    assert!(last.ends_with("house.ddc") && Path::new(last).is_absolute(), "{o}");
    // the pictures to look at: both levels and 3D, none of them in the result folder
    #[cfg(feature = "ai")]
    {
        let pictures: Vec<&Path> = o.lines().map(str::trim).filter(|l| l.ends_with(".png")).map(Path::new).collect();
        assert_eq!(pictures.len(), 4, "{o}");
        assert!(pictures.iter().all(|p| p.is_file() && !p.starts_with(&to)), "{o}");
    }
    let (info, c) = ddc(&["info", last, "--verify"]);
    assert_eq!(c, 0, "{info}");

    // an existing file is kept, and nothing else is added
    std::fs::write(to.join("house.ifc"), b"mine").unwrap();
    std::fs::remove_file(to.join("house.pdf")).unwrap();
    let (o, c) = ddc(&["deliver", &work, "--to", &to_s, "--name", "house", "--export", "ifc", "--export", "pdf"]);
    assert_eq!(c, 2, "{o}");
    assert!(o.contains("--force"), "{o}");
    assert_eq!(std::fs::read(to.join("house.ifc")).unwrap(), b"mine");
    assert!(!to.join("house.pdf").exists());
    let (o, c) = ddc(&["deliver", &work, "--to", &to_s, "--name", "house", "--export", "ifc", "--force"]);
    assert_eq!(c, 0, "{o}");

    // the input is never the output
    let (o, c) = ddc(&["deliver", &work, "--to", &d.to_string_lossy(), "--force"]);
    assert_eq!(c, 2, "{o}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_editor_that_is_not_there_is_said_and_the_files_stay() {
    let d = tmp("open");
    let work = d.join("a.ddc").to_string_lossy().into_owned();
    ddc(&["new", &work, "--quiet"]);
    let o = Command::new(env!("CARGO_BIN_EXE_ddc"))
        .args(["deliver", &work, "--to", &d.join("r").to_string_lossy(), "--open"])
        .env("DDC_APP", d.join("no-such-editor"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(text.contains("not opened") && d.join("r").join("a.ddc").exists(), "{text}");
    assert_eq!(o.status.code(), Some(1));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_failed_delivery_leaves_the_last_one_whole() {
    let d = tmp("held");
    let work = d.join("w.ddc").to_string_lossy().into_owned();
    ddc(&["new", &work, "--quiet"]);
    let to = d.join("r");
    let args = ["deliver", &work, "--to", &to.to_string_lossy().into_owned(), "--name", "house", "--export", "ifc", "--force"];
    let (o, c) = ddc(&args);
    assert_eq!(c, 0, "{o}");
    let project = std::fs::read(to.join("house.ddc")).unwrap();
    // the project is open in the editor
    let claim = ddc_model::ProjectLock::acquire(&to.join("house.ddc")).unwrap();
    let (o, c) = ddc(&args);
    assert!(c == 2 && o.contains("open in the editor"), "{o}");
    drop(claim);
    // another program holds the second file: the first is put back
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(to.join("house.ifc")).unwrap();
        let (o, c) = ddc(&args);
        assert_eq!(c, 2, "{o}");
        drop(held);
    }
    assert_eq!(std::fs::read(to.join("house.ddc")).unwrap(), project);
    assert_eq!(listing(&to).len(), 2);
    assert_eq!(listing(&d).iter().filter(|n| n.starts_with(".ddc-deliver")).count(), 0);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn force_never_deletes_a_folder_of_that_name() {
    let d = tmp("folder");
    let work = d.join("w.ddc").to_string_lossy().into_owned();
    ddc(&["new", &work, "--quiet"]);
    let to = d.join("r");
    std::fs::create_dir_all(to.join("house.pdf")).unwrap();
    std::fs::write(to.join("house.pdf").join("notes.txt"), b"mine").unwrap();
    let (o, c) = ddc(&["deliver", &work, "--to", &to.to_string_lossy(), "--name", "house", "--export", "pdf", "--force"]);
    assert!(c == 2 && o.contains("is a folder"), "{o}");
    assert_eq!(std::fs::read(to.join("house.pdf").join("notes.txt")).unwrap(), b"mine");
    assert_eq!(listing(&to).len(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_delivery_from_an_older_format_verifies() {
    let d = tmp("older");
    let now = d.join("now.ddc").to_string_lossy().into_owned();
    ddc(&["new", &now, "--levels", "2", "--quiet"]);
    let old = d.join("old.ddc").to_string_lossy().into_owned();
    let (o, c) = ddc(&["open", &now, "--export", "ddc:1.6", &old]);
    assert_eq!(c, 0, "{o}");
    let to = d.join("r");
    let (o, c) = ddc(&["deliver", &old, "--to", &to.to_string_lossy()]);
    assert_eq!(c, 0, "{o}");
    let (o, c) = ddc(&["info", &to.join("old.ddc").to_string_lossy(), "--verify"]);
    assert_eq!(c, 0, "{o}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_file_that_fails_its_own_check_is_not_handed_over() {
    let d = tmp("tampered");
    let work = d.join("w.ddc");
    ddc(&["new", &work.to_string_lossy(), "--levels", "2", "--quiet"]);
    let m = ddc_model::Model::open(&work.to_string_lossy()).unwrap();
    m.sql().execute("UPDATE level SET elevation = elevation + 1", []).unwrap();
    drop(m);
    let (o, c) = ddc(&["deliver", &work.to_string_lossy(), "--to", &d.join("r").to_string_lossy()]);
    assert!(c == 2 && o.contains("--verify"), "{o}");
    assert!(listing(&d.join("r")).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}
