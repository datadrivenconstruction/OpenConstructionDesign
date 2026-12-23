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

/// Every place that can register or start an own reader, over the sources of all crates: the AI
/// tools, the MCP and command line servers, scripts, project files and settings have none.
#[test]
fn only_the_import_window_registers_or_starts_an_own_reader() {
    const WINDOW: &str = "app/src/shell/import_win.rs";
    const JOB: &str = "app/src/import.rs";
    // (text, file, times in that file outside its tests)
    let allowed: [(&str, &str, usize); 10] = [
        ("start_own(", JOB, 1),
        ("start_own(", WINDOW, 1),
        ("own::collect(", JOB, 1),
        ("own::register(", WINDOW, 1),
        ("own::repin(", WINDOW, 1),
        ("own::save(", WINDOW, 2),
        ("run_own_reader(", WINDOW, 3),
        ("change_own_readers(", WINDOW, 2),
        ("allow_changed_reader(", WINDOW, 2),
        ("Act::RunOwn(", WINDOW, 2),
    ];
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = vec![];
    for c in std::fs::read_dir(&crates).unwrap().flatten() {
        sources(&c.path().join("src"), &mut files);
    }
    assert!(files.len() > 500, "{}", files.len());
    let mut found = std::collections::BTreeMap::new();
    for file in &files {
        let name = file.strip_prefix(&crates).unwrap().to_string_lossy();
        let name = name.replace('\\', "/");
        if name == "io/src/bridge/own.rs" {
            continue;
        }
        let text = std::fs::read_to_string(file).unwrap().replace('\r', "");
        assert!(!text.contains("own_readers.json"), "{name}");
        let code = text.split("\nmod tests {").next().unwrap();
        for (what, _, _) in &allowed {
            // whole names only: `known::save(` is not `own::save(`
            let part = |c: char| c.is_alphanumeric() || c == '_';
            let n = code
                .match_indices(what)
                .filter(|(i, _)| !code[..*i].ends_with(part))
                .count();
            if n > 0 {
                found.insert((what.to_string(), name.clone()), n);
            }
        }
    }
    let allowed = allowed
        .iter()
        .map(|(w, f, n)| ((w.to_string(), f.to_string()), *n));
    assert_eq!(found, allowed.collect());
}

fn sources(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// A shell script as a reader: it starts a long `sleep` and notes its process id.
#[cfg(unix)]
fn family(name: &str, then: &str) -> (own::Reader, PathBuf, PathBuf) {
    let dir = scratch(name);
    let pid = dir.join("pid");
    let _ = std::fs::remove_file(&pid);
    let script = dir.join("reader.sh");
    let text = format!(
        "sleep 600 >/dev/null &\necho $! > '{}'\n{then}\n",
        pid.display()
    );
    std::fs::write(&script, text).unwrap();
    let r = own::register("/bin/sh".as_ref(), Some(&script), "mine", &[]).unwrap();
    (r, input(name), pid)
}

/// Waits for the noted process to be gone (a zombie counts as gone).
#[cfg(unix)]
fn assert_ended(pid: &std::path::Path) {
    let pid = std::fs::read_to_string(pid).expect("the script noted its child");
    let start = Instant::now();
    loop {
        let out = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", pid.trim()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if state.is_empty() || state.starts_with('Z') {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "child alive: {state}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(unix)]
#[test]
fn the_time_limit_ends_the_readers_children() {
    let (r, file, pid) = family("group-time", "wait");
    let mut o = options("");
    o.total_timeout = Duration::from_secs(3);
    let e = own::collect(&r, &file, o, &mut |_| {}).unwrap_err();
    assert!(matches!(e, BridgeError::Timeout(_)), "{e:?}");
    assert_ended(&pid);
}

#[cfg(unix)]
#[test]
fn cancel_ends_the_readers_children() {
    let (r, file, pid) = family("group-cancel", "wait");
    let cancel = Arc::new(AtomicBool::new(false));
    let o = own::options(cancel.clone());
    let noted = pid.clone();
    let click = std::thread::spawn(move || {
        while std::fs::metadata(&noted).map_or(true, |m| m.len() == 0) {
            std::thread::sleep(Duration::from_millis(50));
        }
        cancel.store(true, Ordering::Relaxed);
    });
    let e = own::collect(&r, &file, o, &mut |_| {}).unwrap_err();
    assert!(matches!(e, BridgeError::Cancelled), "{e:?}");
    click.join().unwrap();
    assert_ended(&pid);
}

/// The program dies but its child keeps stderr open: the run still ends, and so does the child.
#[cfg(unix)]
#[test]
fn a_child_holding_stderr_does_not_hang_the_run() {
    let (r, file, pid) = family("group-stderr", "exit 3");
    let start = Instant::now();
    let e = own::collect(&r, &file, options(""), &mut |_| {}).unwrap_err();
    assert!(matches!(e, BridgeError::Crashed(_)), "{e:?}");
    assert!(start.elapsed() < Duration::from_secs(60));
    assert_ended(&pid);
}
