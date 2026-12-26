// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// probe, never merged: appended to app_e2e_b/headless_import_disk.rs of every side

#[test]
#[ignore]
fn probe_import_time() {
    for n in [12000, 24000] {
        let ifc = big_ifc(n, "probe_import_time.ifc");
        let size = std::fs::metadata(&ifc).unwrap().len();
        for round in 0..3 {
            let r = report(&ifc, &temp_file("probe_import_time.json"), None, false);
            eprintln!("PROBE walls {n} bytes {size} round {round} import_ms {} phases {}", r["import_ms"], r["phases"]);
        }
    }
}
