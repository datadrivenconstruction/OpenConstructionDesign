// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A long `ddc render --json`: one JSON document on stdout, the storeys on stderr.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use ddc_geom::member::Shape;
use ddc_model::{ColumnSpec, Model};
use serde_json::Value;

fn tower(file: &Path) {
    let mut m = Model::open(":memory:").unwrap();
    let ty = m.add_member_type("C", &Shape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
    let lv: Vec<i64> = (0..31).map(|k| m.add_level(&format!("Étage {k}"), f64::from(k) * 3.5).unwrap()).collect();
    let mut all = vec![];
    for w in lv.windows(2) {
        for i in 0..40 {
            all.push(ColumnSpec {
                level: w[0],
                top_level: Some(w[1]),
                member_type: ty,
                structural: true,
                at: (f64::from(i % 8) * 5.0, f64::from(i / 8) * 5.0),
                base_offset: 0.0,
                top_offset: 0.0,
                rotation: 0.0,
                top_at: None,
            });
        }
    }
    m.add_columns(&all).unwrap();
    m.save_project_to(file, &mut |_, _| Ok(())).unwrap();
}

fn note(s: &str) {
    let _ = writeln!(std::io::stderr(), "RESULT {s}");
}

fn good(how: &str, out: &[u8], err: &[u8], code: Option<i32>, png: &Path, told: bool) {
    let v: Value = serde_json::from_slice(out).unwrap_or_else(|e| panic!("{how}: stdout is not one JSON document: {e}\n{}", String::from_utf8_lossy(out)));
    let err = std::str::from_utf8(err).unwrap();
    assert_eq!((code, v["exit"].as_i64(), v["command"].as_str()), (Some(0), Some(0), Some("render")), "{how}: {v} {err}");
    assert!(std::fs::metadata(png).unwrap().len() > 1000, "{how}");
    assert!(!String::from_utf8_lossy(out).contains("building floor"), "{how}");
    let floors = err.lines().filter(|l| l.starts_with("render: building floor ") && l.contains(" of 31 (Étage ")).count();
    assert!(err.lines().all(|l| l.starts_with("render: ")), "{how}: {err}");
    assert_eq!(floors > 0, told, "{how}: {err}");
    note(&format!("{how}: exit {code:?}, stdout {} bytes one JSON, stderr {} lines, {floors} with a storey, first: {:?}", out.len(), err.lines().count(), err.lines().next()));
    std::fs::remove_file(png).unwrap();
}

#[test]
fn a_long_render_keeps_stdout_one_json_document() {
    let exe = env!("CARGO_BIN_EXE_ddc");
    let d = std::env::temp_dir().join(format!("ddc-render-long-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let (p, png) = (d.join("tower.ddc"), d.join("tower.png"));
    tower(&p);
    let cmd = |extra: &[&str]| {
        let mut c = Command::new(exe);
        c.arg("render").arg(&p).arg("--out").arg(&png).arg("--json").args(extra);
        c
    };

    let t = std::time::Instant::now();
    let o = cmd(&[]).output().unwrap();
    note(&format!("took {:.1} s", t.elapsed().as_secs_f64()));
    good("pipe", &o.stdout, &o.stderr, o.status.code(), &png, true);

    let f = d.join("handle.json");
    let o = cmd(&[]).stdout(Stdio::from(std::fs::File::create(&f).unwrap())).output().unwrap();
    good("file handle", &std::fs::read(&f).unwrap(), &o.stderr, o.status.code(), &png, true);

    let (f, e) = (d.join("shell.json"), d.join("shell.txt"));
    let line = format!("\"{exe}\" render \"{}\" --out \"{}\" --json > \"{}\" 2> \"{}\"", p.display(), png.display(), f.display(), e.display());
    let st = if cfg!(windows) {
        let bat = d.join("go.bat");
        std::fs::write(&bat, format!("@echo off\r\n{line}\r\nexit /b %ERRORLEVEL%\r\n")).unwrap();
        Command::new("cmd").arg("/C").arg(&bat).status().unwrap()
    } else {
        Command::new("sh").arg("-c").arg(&line).status().unwrap()
    };
    good("shell redirect", &std::fs::read(&f).unwrap(), &std::fs::read(&e).unwrap(), st.code(), &png, true);

    let o = cmd(&["--quiet"]).output().unwrap();
    good("quiet", &o.stdout, &o.stderr, o.status.code(), &png, false);

    let o = Command::new(exe).args(["render", "missing.ddc", "--json"]).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((o.status.code(), v["exit"].as_i64()), (Some(2), Some(2)), "{v}");
    assert!(v["error"].is_string(), "{v}");
    note(&format!("missing project: exit 2, {v}"));
    let _ = std::fs::remove_dir_all(&d);
}
