// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc-app --file` builds a big import on a working file: the same model as in memory, no
//! slower, and its peak memory bounded by the file size, per phase in the report.

use crate::e2e_common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use ddc_app::editor::{Editor, OpFn};
use ddc_app::headless_file::{self as hf, FileArgs};
use ddc_model::{Model, WallSpec};
use e2e_common::temp_file;

const CHILD_ENV: &str = "DDC_IMPORT_DISK_CHILD";
/// Test binary, allocator, fonts and SQLite: what a tiny import already costs.
const FIXED_OVERHEAD: u64 = 400 << 20;
/// Imports timed on each side, always all of them.
const ROUNDS: usize = 4;

/// The big imports of this file run one after another: each would slow down the other's times.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn no_render(_: hf::Loaded, _: &FileArgs) -> Result<serde_json::Value, String> {
    Err("render is not expected here".into())
}

/// `n` separate walls on a grid, written as one IFC file.
fn big_ifc(n: usize, name: &str) -> PathBuf {
    let mut ed = Editor::new_in_memory().unwrap();
    let (l, t) = (ed.level, ed.types[1].id);
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        let side = (n as f64).sqrt().ceil() as usize;
        for k in 0..n {
            let (x, y) = ((k % side) as f64 * 5.0, (k / side) as f64 * 5.0);
            m.add_wall(&WallSpec {
                a: (x, y),
                b: (x + 4.0, y),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })?;
        }
        Ok(())
    })))
    .unwrap();
    let p = temp_file(name);
    std::fs::write(&p, ddc_io::ifc::export_ifc(&ed.model).unwrap()).unwrap();
    p
}

fn report(ifc: &Path, out: &Path, save: Option<&Path>, in_memory: bool) -> serde_json::Value {
    let mut v = vec!["--file", ifc.to_str().unwrap(), "--report-json", out.to_str().unwrap()];
    if let Some(s) = save {
        v.extend(["--save", s.to_str().unwrap()]);
    }
    let argv: Vec<String> = v.iter().map(|s| s.to_string()).collect();
    let a = hf::parse(&argv).unwrap().unwrap();
    hf::set_in_memory(in_memory);
    let code = hf::run(&a, &mut no_render);
    hf::set_in_memory(false);
    let r: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
    assert_eq!(code, 0, "{r}");
    r
}

/// Walls of a saved project as sorted end points, the geometry both paths must agree on.
fn walls_of(p: &Path) -> Vec<String> {
    let m = Model::open(p.to_str().unwrap()).unwrap();
    let mut v: Vec<String> = m
        .sql()
        .prepare("SELECT ax, ay, bx, by, height FROM wall")
        .unwrap()
        .query_map([], |r| {
            Ok(format!(
                "{:.4} {:.4} {:.4} {:.4} {:.4}",
                r.get::<_, f64>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?
            ))
        })
        .unwrap()
        .map(|x| x.unwrap())
        .collect();
    v.sort();
    v
}

#[test]
fn big_ifc_on_disk_equals_in_memory_and_is_not_slower() {
    let _alone = alone();
    let ifc = big_ifc(3000, "import_disk_eq.ifc");
    let (sm, sd) = (temp_file("import_disk_mem.ddc"), temp_file("import_disk_disk.ddc"));
    let mem = report(&ifc, &temp_file("import_disk_mem.json"), Some(&sm), true);
    let disk = report(&ifc, &temp_file("import_disk_disk.json"), Some(&sd), false);
    assert_eq!((mem["work"].as_str(), disk["work"].as_str()), (Some("memory"), Some("disk")));
    assert_eq!(mem["counts"], disk["counts"]);
    assert_eq!(disk["counts"]["wall"], 3000);
    assert_eq!(mem["warnings"], disk["warnings"]);
    assert_eq!(disk["save"]["reopen_match"], true, "{}", disk["save"]);
    assert_eq!(walls_of(&sm), walls_of(&sd));
    // every step that ran has its time and memory, in order
    let names: Vec<&str> =
        disk["phases"].as_array().unwrap().iter().map(|p| p["phase"].as_str().unwrap()).collect();
    assert_eq!(names, ["prepare", "import", "check", "save"]);
    for p in disk["phases"].as_array().unwrap() {
        assert!(p["ms"].as_f64().unwrap() >= 0.0 && p["peak_memory_bytes"].as_u64().is_some(), "{p}");
    }
    // the bulk transaction stays one commit: disk costs the WAL write only (noise margin)
    let ms = |r: &serde_json::Value| r["import_ms"].as_f64().unwrap();
    let (mut tms, mut tds) = (vec![ms(&mem)], vec![ms(&disk)]);
    let out = temp_file("import_disk_again.json");
    for round in 1..ROUNDS {
        // the side that goes first changes, so a machine that slows down costs both the same
        for in_memory in [round % 2 == 0, round % 2 == 1] {
            let t = ms(&report(&ifc, &out, None, in_memory));
            let side = if in_memory { &mut tms } else { &mut tds };
            side.push(t);
        }
    }
    let best = |v: &[f64]| v.iter().copied().fold(f64::INFINITY, f64::min);
    let (tm, td) = (best(&tms), best(&tds));
    // not eprintln!: its text is dropped when the test passes
    let _ = writeln!(
        std::io::stderr(),
        "IMPORT-DISK best {td:.0} ms on disk, {tm:.0} ms in memory, ratio {:.3}; disk {tds:.0?} memory {tms:.0?}",
        td / tm
    );
    assert!(td <= tm * 1.25 + 250.0, "on disk {td} ms vs in memory {tm} ms");
}

/// Run alone in a child process, so the peak is this import's and no other test's.
#[test]
fn big_ifc_import_child() {
    let Ok(ifc) = std::env::var(CHILD_ENV) else { return };
    let ifc = PathBuf::from(ifc);
    report(&ifc, &ifc.with_extension("json"), None, false);
}

#[test]
fn big_ifc_import_peak_memory_is_bounded_by_the_file() {
    let _alone = alone();
    let ifc = big_ifc(12000, "import_disk_peak.ifc");
    let size = std::fs::metadata(&ifc).unwrap().len();
    let st = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["headless_import_disk::big_ifc_import_child", "--exact", "--test-threads=1"])
        .env(CHILD_ENV, &ifc)
        .status()
        .unwrap();
    assert!(st.success());
    let r: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(ifc.with_extension("json")).unwrap())
            .unwrap();
    assert_eq!((r["ok"].as_bool(), r["work"].as_str()), (Some(true), Some("disk")), "{r}");
    assert_eq!(r["counts"]["wall"], 12000);
    let peak = r["peak_memory_bytes"].as_u64().expect("peak memory measured");
    let bound = 2 * size + FIXED_OVERHEAD;
    assert!(peak <= bound, "peak {peak} B > 2 x {size} B + {FIXED_OVERHEAD} B; phases {}", r["phases"]);
}

/// Probe: the comparison measured again and again.
mod again {
    #[test]
    fn turn_01() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
    #[test]
    fn turn_02() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
    #[test]
    fn turn_03() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
    #[test]
    fn turn_04() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
    #[test]
    fn turn_05() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
    #[test]
    fn turn_06() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
    #[test]
    fn turn_07() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
    #[test]
    fn turn_08() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
    #[test]
    fn turn_09() {
        super::big_ifc_on_disk_equals_in_memory_and_is_not_slower();
    }
}
