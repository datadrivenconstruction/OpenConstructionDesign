// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An export that fails leaves the old file as it was: the new one is written beside it first.

#[test]
fn a_dxf_that_cannot_be_written_leaves_the_old_one() {
    let d = std::env::temp_dir().join(format!("ddc-io-safe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let out = d.join("plan.dxf");
    // the name the new file is built under is taken: the write fails before it is whole
    std::fs::create_dir_all(d.join("plan.dxf.part")).unwrap();
    std::fs::write(&out, "old").unwrap();
    assert!(ddc_io::dxf::write_file(&Default::default(), &out).is_err());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "old");
    let _ = std::fs::remove_dir_all(&d);
}
