// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The main thread of the Windows app gets the stack the linker wrote into the executable:
//! read from the built file, which is not run.
#![cfg(all(windows, target_env = "msvc", feature = "desktop"))]

#[test]
fn the_main_thread_of_the_app_has_16_mb_of_stack() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_ddc-app")).unwrap();
    let u = |at: usize, n: usize| exe[at..at + n].iter().rev().fold(0u64, |v, b| v << 8 | u64::from(*b));
    let pe = u(0x3c, 4) as usize;
    assert_eq!(&exe[pe..pe + 4], b"PE\0\0");
    let optional = pe + 24;
    assert_eq!(u(optional, 2), 0x20b, "a 64-bit image");
    // SizeOfStackReserve
    let reserve = u(optional + 72, 8);
    // written past the capture of the test harness, so a green run shows the number
    use std::io::Write as _;
    writeln!(std::io::stdout(), "main thread stack reserve: {reserve} bytes").unwrap();
    assert_eq!(reserve, 16 << 20);
}
