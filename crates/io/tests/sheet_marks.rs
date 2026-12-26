// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every mark of every sheet of the reference models, in drawing order and to the last bit of each
//! number: the number of threads must not show in a drawing. `golden_sheets` rounds and sorts, so
//! it cannot see that.

use ddc_geom::layered::on_threads;
use ddc_io::sheets::dset_fixture::{building, typical_building, unmarked_building};
use ddc_io::sheets::{plan_drawing_set, print_composed, Ctx, DsetOptions, LengthUnits, Mark, Table};
use ddc_model::Model;
use std::io::Write;

type Marks = Vec<(Option<usize>, Mark)>;

fn sheets(mut m: Model) -> Vec<(String, Marks)> {
    let text = |k: &str| k.to_string();
    let none = |_: &str| -> Option<Table> { None };
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();
    m.sheets().unwrap().into_iter().map(|(id, def)| (def.number, print_composed(&m, id, &ctx).unwrap().drawing.marks)).collect()
}

/// FNV-1a over the marks as Rust writes them: a number so written reads back as the same bits.
fn hash(m: &Marks) -> u64 {
    format!("{m:?}").bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

#[test]
fn the_marks_of_a_sheet_do_not_depend_on_the_number_of_threads() {
    let models: [(&str, fn() -> Model); 3] = [
        ("typical3", || typical_building(3).unwrap().0),
        ("unmarked1", || unmarked_building(1).unwrap().0),
        ("through2", || building(2).unwrap().0),
    ];
    let mut log = String::new();
    for (name, make) in models {
        let one = on_threads(1, || sheets(make()));
        let eight = on_threads(8, || sheets(make()));
        assert_eq!(one.len(), eight.len());
        for ((n, a), (_, b)) in one.iter().zip(&eight) {
            let first = a.iter().zip(b).position(|(x, y)| format!("{x:?}") != format!("{y:?}"));
            assert_eq!((a.len(), first), (b.len(), None), "{name} {n}: mark {first:?} differs");
            log += &format!("SHEET-MARKS {name} {n} {} {:016x}\n", a.len(), hash(a));
        }
    }
    // past the capture of the test harness: two commits are compared by these lines of their logs
    std::io::stderr().write_all(log.as_bytes()).unwrap();
}
