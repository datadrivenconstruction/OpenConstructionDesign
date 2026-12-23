// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Trial of an exact solid kernel against formulas, sampling and our mesh boolean.

pub mod cases;
#[cfg(feature = "mesh")]
pub mod facets;
pub mod hist;
#[cfg(feature = "kernel")]
pub mod judge;
#[cfg(feature = "kernel")]
pub mod adapter;
pub mod solid;
pub mod tris;
pub mod vec;

/// Cases there are.
#[no_mangle]
pub extern "C" fn case_count() -> usize {
    cases::all().len()
}

/// Runs a case; the line it leaves starts at `line_ptr`. Returns its length.
#[no_mangle]
pub extern "C" fn case_run(i: usize) -> usize {
    #[cfg(feature = "kernel")]
    let s = judge::run(i, judge::Spoil::No);
    #[cfg(not(feature = "kernel"))]
    let s = format!("{:?}", cases::all()[i].hist.volume());
    let n = s.len();
    *LINE.lock().unwrap() = s;
    n
}

#[no_mangle]
pub extern "C" fn line_ptr() -> *const u8 {
    LINE.lock().unwrap().as_ptr()
}

static LINE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
