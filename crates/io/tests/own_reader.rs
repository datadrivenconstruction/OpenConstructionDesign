// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own readers: a registered, unsigned program; hanging, lying and replaced programs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ddc_io::bridge::{self, own, BridgeError, RunOptions};
use ddc_model::Model;

const EXE: &str = env!("CARGO_BIN_EXE_ddc-bridge-sample");

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-own-reader-{}-{name}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    d
}

fn input(name: &str) -> PathBuf {
    let p = scratch(name).join("house.mine");
    std::fs::write(&p, b"any bytes").unwrap();
    p
}

fn reader() -> own::Reader {
    own::register(EXE.as_ref(), None, "mine", &[]).unwrap()
}

fn options(fault: &str) -> RunOptions {
    let mut o = own::options(Arc::new(AtomicBool::new(false)));
    if !fault.is_empty() {
        o.extra_args = vec!["--fault".into(), fault.into()];
    }
    o
}

/// What the interface does: collect on a worker, then import as one operation.
fn read(m: &mut Model, o: RunOptions) -> Result<bridge::Report, BridgeError> {
    let file = input("read");
    let frames = own::collect(&reader(), &file, o, &mut |_| {})?;
    bridge::import_frames(m, &file, frames)
}

#[test]
fn a_registered_reader_brings_its_elements() {
    let mut m = Model::open(":memory:").unwrap();
    let r = read(&mut m, options("")).unwrap();
    assert_eq!(r.bridge, "ddc-bridge-sample");
    assert!(r.walls > 0);
}

#[test]
fn a_hanging_reader_is_ended_by_the_time_limit() {
    let started = Instant::now();
    let o = RunOptions {
        total_timeout: Duration::from_secs(2),
        ..options("hang")
    };
    let e = read(&mut Model::open(":memory:").unwrap(), o).unwrap_err();
    assert!(matches!(e, BridgeError::Timeout(_)), "{e:?}");
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[test]
fn a_hanging_reader_can_be_cancelled() {
    let o = options("hang");
    let cancel = o.cancel.clone().unwrap();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        cancel.store(true, Ordering::Relaxed);
    });
    let e = read(&mut Model::open(":memory:").unwrap(), o).unwrap_err();
    t.join().unwrap();
    assert!(matches!(e, BridgeError::Cancelled), "{e:?}");
}

#[test]
fn a_lying_reader_leaves_the_model_unchanged() {
    for fault in [
        "count",
        "malformed",
        "oversize",
        "truncate",
        "crash-after-end",
    ] {
        let mut m = Model::open(":memory:").unwrap();
        read(&mut m, options(fault)).unwrap_err();
        let n: i64 = m
            .sql()
            .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{fault}");
    }
}

#[test]
fn more_output_than_allowed_stops_the_run() {
    let mut o = options("");
    o.limits.bytes = 16;
    let e = read(&mut Model::open(":memory:").unwrap(), o).unwrap_err();
    assert!(matches!(e, BridgeError::TooLarge(_)), "{e:?}");
}

#[test]
fn a_replaced_program_does_not_start() {
    let copy = scratch("swap").join(format!("reader{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(EXE, &copy).unwrap();
    let r = own::register(&copy, None, "mine", &[]).unwrap();
    own::unchanged(&r).unwrap();
    std::fs::write(&copy, b"something else").unwrap();
    let e = own::collect(&r, &input("swap"), options(""), &mut |_| {}).unwrap_err();
    assert!(matches!(e, BridgeError::Untrusted(_)), "{e:?}");
}

#[test]
fn registration_refuses_what_must_not_run() {
    assert!(own::register("relative.exe".as_ref(), None, "mine", &[]).is_err());
    assert!(own::register(r"\\server\share\x.exe".as_ref(), None, "mine", &[]).is_err());
    assert!(own::register(EXE.as_ref(), None, "rvt", &["rvt"]).is_err());
    assert!(own::register(EXE.as_ref(), None, "../x", &[]).is_err());
    assert!(own::register(EXE.as_ref(), None, "", &[]).is_err());
    let list = scratch("list").join("own_readers.json");
    let r = own::register(EXE.as_ref(), None, ".Mine, other", &[]).unwrap();
    assert!(r.reads("MINE") && r.reads("other"));
    own::save(&list, std::slice::from_ref(&r)).unwrap();
    assert_eq!(own::load(&list), vec![r]);
}

#[test]
fn the_documented_example_reads_two_boxes() {
    let found = ["python3", "python"].iter().find_map(|name| {
        let o = std::process::Command::new(name)
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .ok()?;
        let exe = PathBuf::from(String::from_utf8(o.stdout).ok()?.trim());
        (o.status.success() && exe.is_file()).then_some(exe)
    });
    let Some(python) = found else {
        eprintln!("skipped: no Python on this machine");
        return;
    };
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/plugins/own_reader_example.py")
        .canonicalize()
        .unwrap();
    // canonicalize gives the \\?\ form on Windows, which the interpreter need not accept
    let script = PathBuf::from(script.to_string_lossy().trim_start_matches(r"\\?\"));
    let file = scratch("example").join("site.boxes");
    std::fs::write(&file, "0 0 0 4 3 2 shed\n5 0 0 1 1 1 box two\n").unwrap();
    let r = own::register(&python, Some(&script), "boxes", &[]).unwrap();
    let frames = own::collect(&r, &file, options(""), &mut |_| {}).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    assert_eq!(
        bridge::import_frames(&mut m, &file, frames).unwrap().meshes,
        2
    );
}
