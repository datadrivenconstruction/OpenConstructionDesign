// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A command that fails to write its file leaves the old one whole, and never replaces a file
//! of the person unasked.

#![cfg(feature = "ai")]

use std::path::{Path, PathBuf};
use std::process::Command;

fn ddc(args: &[&str]) -> (String, Option<i32>) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).output().unwrap();
    (
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)),
        o.status.code(),
    )
}

/// A folder with a project of one wall.
fn project(name: &str) -> (PathBuf, String) {
    let d = std::env::temp_dir().join(format!("ddc-cli-safe-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("house.ddc").to_string_lossy().into_owned();
    let args = r#"{"title":"Wall","cat":"wall","items":[{"a":[0,0],"b":[8,0]}]}"#;
    let (text, code) = ddc(&["tool", "create_elements", args, "--out", &p]);
    assert_eq!(code, Some(0), "{text}");
    (d, p)
}

/// Puts a folder where the new file of `out` is built: the write fails.
fn block(out: &Path) {
    let mut part = out.as_os_str().to_owned();
    part.push(".part");
    std::fs::create_dir_all(part).unwrap();
}

#[test]
fn a_render_that_cannot_be_written_leaves_the_old_picture() {
    let (d, p) = project("render");
    let out = d.join("view.png");
    std::fs::write(&out, b"\x89PNG old").unwrap();
    block(&out);
    let (text, code) = ddc(&["render", &p, "--size", "64", "--out", out.to_str().unwrap()]);
    assert_ne!(code, Some(0), "{text}");
    assert_eq!(std::fs::read(&out).unwrap(), b"\x89PNG old");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_second_ai_photo_keeps_the_pictures_of_the_first() {
    let (d, p) = project("photo");
    let out = d.join("out");
    let run = |size: &str| {
        let (text, code) = ddc(&[
            "ai-photo",
            &p,
            "--out",
            out.to_str().unwrap(),
            "--size",
            size,
            "--model",
            "m/x",
        ]);
        assert_eq!(code, Some(0), "{text}");
    };
    run("64");
    let first = std::fs::read(out.join("view_mask.png")).unwrap();
    run("96");
    assert_eq!(std::fs::read(out.join("view_mask.png")).unwrap(), first);
    assert!(out.join("view-2_mask.png").is_file());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn ai_refuses_an_out_that_exists_before_it_asks_anybody() {
    let (d, p) = project("ai");
    let out = d.join("report.ddc");
    std::fs::write(&out, "precious").unwrap();
    let (text, code) = ddc(&[
        "ai",
        "--project",
        &p,
        "--profile",
        "none",
        "--apply",
        "--out",
        out.to_str().unwrap(),
        "draw",
    ]);
    assert_ne!(code, Some(0), "{text}");
    assert!(text.contains("--force"), "{text}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "precious");
    let _ = std::fs::remove_dir_all(&d);
}
