// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Memory of the STEP text check and of the in-memory IFC export, at a small scale of the
//! 300 m tower (518 826 solids, a 2.67 GB file): the check once held four bytes per character
//! plus a copy of the text (10.7 GB in one block) and aborted the process; the export doubled one
//! buffer. Peaks are counted by a wrapping allocator; the tests take turns.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

use ddc_io::ifc::{self, step_problem};
use ddc_model::{LayerSpec, Model, WallSpec};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static TURN: Mutex<()> = Mutex::new(());

fn grow(n: usize) {
    let now = LIVE.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(now, Relaxed);
}

// SAFETY: forwards to the system allocator and only keeps counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            grow(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(l);
        if !p.is_null() {
            grow(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = System.realloc(p, l, new);
        if !q.is_null() {
            // a moving realloc holds both blocks for a moment
            grow(new);
            LIVE.fetch_sub(l.size(), Relaxed);
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Bytes allocated above the level at the start of `f`, at the highest point.
fn peak_of<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let base = LIVE.load(Relaxed);
    PEAK.store(base, Relaxed);
    let out = f();
    (out, PEAK.load(Relaxed).saturating_sub(base))
}

/// A DATA section of `n` entities in the shape of an export (points, loops of earlier points),
/// one reference in a hundred pointing forward.
fn step_text(n: usize) -> String {
    let mut t = String::from("ISO-10303-21;\nHEADER;\nFILE_NAME('t.ifc','',(''),(''),'','','');\nENDSEC;\nDATA;\n");
    for k in 1..=n {
        if k.is_multiple_of(3) {
            let fwd = if k.is_multiple_of(100) && k < n { k + 1 } else { k - 1 };
            let _ = writeln!(t, "#{k}=IFCPOLYLOOP((#{},#{},#{fwd}));", k - 2, k - 1);
        } else {
            let _ = writeln!(t, "#{k}=IFCCARTESIANPOINT(({k}.,2.5,-3.));");
        }
    }
    t.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    t
}

#[test]
fn the_step_check_holds_no_copy_of_the_text() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let n = 200_000;
    let text = step_text(n);
    let (got, peak) = peak_of(|| step_problem(&text));
    assert_eq!(got, Ok(n));
    // the ids fit a bit set: far below one byte per character of the text
    assert!(peak <= text.len() / 8, "the check of {} bytes took {peak} bytes at its peak", text.len());

    // point #n-3 renamed: the loop #n-2 on line 5 + n-2 is the first to miss it
    let gone = n - 3;
    let cut = text.replace(&format!("#{gone}=IFCCARTESIANPOINT"), &format!("#{}=IFCCARTESIANPOINT", n + 7));
    assert_eq!(step_problem(&cut), Err(format!("line {}: dangling reference #{gone}", 5 + n - 2)));
}

#[test]
fn the_step_check_reads_as_before() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let ok = "HEADER;/* DATA; #9 */\nDATA;\n#1=IFCLABEL('/* not a comment #7');\n/* #8=X(); */\n#2=IFCX(#3,#1);\n#3=IFCY(1.);\nENDSEC;\n#4=IFCZ(#99);\n";
    assert_eq!(step_problem(ok), Ok(3));
    // a written id keeps its spelling: #01 is not #1
    assert_eq!(step_problem("DATA;\n#1=IFCX(#01);\n"), Err("line 2: dangling reference #01".to_string()));
    assert_eq!(step_problem("DATA;\n#01=IFCX(#01);\n"), Ok(1));
    // the first dangling reference in file order, forward ones included
    assert_eq!(
        step_problem("DATA;\n#1=IFCX(#5);\n#2=IFCX(#4);\n#4=IFCY(#9);\n"),
        Err("line 2: dangling reference #5".to_string())
    );
    // ids past the bit set and beyond 18 digits
    let big = "DATA;\n#99999999999=IFCX(#1234567890123456789012);\n#1234567890123456789012=IFCY(#99999999999);\n";
    assert_eq!(step_problem(big), Ok(2));
    assert_eq!(step_problem("DATA;\n#1=IFCX(#);\n"), Err("line 2: dangling reference #".to_string()));
    assert_eq!(step_problem("DATA;\n#=IFCX(#);\n"), Ok(1));
    assert_eq!(step_problem("DATA;\n#1 = IFCX((1,2),3);\n#2=IFCY(#1);\n"), Ok(2));
    assert_eq!(step_problem("DATA;\n#1=IFCX(1);\n#2=IFCY(\n#1,\n(2,);\n").unwrap_err(), "line 5: unexpected ',' before ')'");
    assert_eq!(step_problem("DATA;\nENDSEC;\n"), Err("no entities in DATA".to_string()));
    assert_eq!(step_problem("DA/* x */TA;\n#1=IFCX(2);\n"), Ok(1));
}

fn walls(n: usize) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let layer = LayerSpec {
        material: "Brick".into(),
        thickness: 0.2,
    };
    let wt = m.add_wall_type("W", &[layer]).unwrap();
    let specs: Vec<WallSpec> = (0..n)
        .map(|k| {
            let (x, y) = ((k % 40) as f64 * 2.0, (k / 40) as f64 * 2.0);
            WallSpec {
                a: (x, y),
                b: (x + 1.5, y),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: Some(0.0),
            }
        })
        .collect();
    m.add_walls(&specs).unwrap();
    m
}

#[test]
fn the_in_memory_export_is_one_buffer_of_its_exact_size() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let m = walls(1200);
    let text = ifc::export_ifc(&m).unwrap();
    assert!(text.len() > 1 << 20, "{} bytes is below the size class", text.len());
    assert_eq!(text.capacity(), text.len(), "the file text was grown by doubling");
    assert_eq!(step_problem(&text).map(|n| n > 1200), Ok(true));
}

/// What a save to a file holds over one more byte of file, against the text export that holds
/// the file and its post-pass copy. Two sizes, so the fixed reserves of the index cancel out.
#[test]
fn the_ifc_save_holds_a_fraction_of_the_file_it_writes() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ddc-ifc-save-mem-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let opts = ifc::IfcOptions {
        schema: ifc::IfcSchema::Ifc4x3,
        timestamp: Some("2026-01-01T00:00:00".into()),
        length_unit: Some(ifc::LengthUnit::Millimetre),
        ..Default::default()
    };
    let mut rows = vec![];
    for n in [400, 1600] {
        let m = walls(n);
        let path = dir.join(format!("w{n}.ifc"));
        let (st, save) = peak_of(|| ifc::export_ifc_file_with(&m, &path, "w.ifc", None, &opts).unwrap());
        let size = std::fs::metadata(&path).unwrap().len() as f64;
        assert_eq!(st.bytes as f64, size);
        let (_, text) = peak_of(|| ifc::export_ifc_with(&m, &opts).unwrap());
        rows.push((size, save as f64, text as f64));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let ((s0, f0, t0), (s1, f1, t1)) = (rows[0], rows[1]);
    let (save, text) = ((f1 - f0) / (s1 - s0), (t1 - t0) / (s1 - s0));
    // straight to stderr, past the test harness capture: the numbers show in every CI log
    let _ = writeln!(
        std::io::stderr(),
        "ifc save of {s0} and {s1} bytes: peak per file byte {save:.3} saved, {text:.3} as text; peaks {f0} {f1} / {t0} {t1}"
    );
    assert!(save < 0.5, "the save holds {save:.3} bytes per byte of the file");
    assert!(text > 2.0, "the text export holds the file and its copy: {text:.3}");
}
