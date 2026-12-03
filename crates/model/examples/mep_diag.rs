// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What changes when a run gets a path: mep_diag file run "x y z;x y z". Edits the given file.
use ddc_model::{parse_points, ClashParams, ClashSide, Model, CLASH_CATS};

fn texts(m: &Model) -> Vec<String> {
    let mut out: Vec<String> =
        m.mep_check_all().unwrap().iter().flat_map(|c| c.issues.iter().map(|i| format!("{} {i:?}", c.system))).collect();
    let p = ClashParams {
        a: ClashSide::cats(&["pipe"]),
        b: ClashSide::cats(&CLASH_CATS),
        tolerance: 0.01,
        clearance: false,
    };
    for h in m.clash_find(&p).unwrap() {
        out.push(format!("CLASH {:?} {:?} {:.7} lo {:.3?} hi {:.3?}", h.a, h.b, h.volume, h.lo, h.hi));
    }
    out
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut m = Model::open(&a[1]).unwrap();
    m.set_mep_country("de").unwrap();
    let run: i64 = a[2].parse().unwrap();
    for r in m.mep_systems().unwrap() {
        println!("SYSTEM {} {} {:?}", r.id, r.name, m.mep_runs(Some(r.id)).unwrap());
    }
    let mut b = texts(&m);
    let mut s = m.mep_run(run).unwrap();
    s.points = parse_points(&a[3]).unwrap();
    s.slope = 0.0;
    match m.update_mep_run(run, &s) {
        Err(e) => println!("EDIT REFUSED {e}"),
        Ok(()) => {
            for x in texts(&m) {
                match b.iter().position(|y| *y == x) {
                    Some(k) => drop(b.remove(k)),
                    None => println!("NEW  {x}"),
                }
            }
            for x in b {
                println!("GONE {x}");
            }
        }
    }
}
