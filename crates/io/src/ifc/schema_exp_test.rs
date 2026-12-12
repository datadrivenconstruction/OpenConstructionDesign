// SPDX-License-Identifier: AGPL-3.0-only
//! The IFC4X3 EXPRESS schema (CC BY-ND 4.0) is not stored in the repository; tests get it here.

use std::path::PathBuf;
use std::sync::OnceLock;

/// Text of the pinned schema: `$DDC_IFC4X3_EXP`, else `crates/io/data/ifc/` (git-ignored). A missing or
/// wrong file is fetched once by `tools/fetch_ifc4x3_schema.py` (pinned URL and sha256); this panics with
/// the script's message when that fails (offline, hash mismatch).
pub(crate) fn ifc4x3_exp() -> &'static str {
    static EXP: OnceLock<String> = OnceLock::new();
    EXP.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let script = root.join("../../tools/fetch_ifc4x3_schema.py");
        let mut last = String::from("python was not found");
        for py in ["python3", "python", "py"] {
            match std::process::Command::new(py).arg(&script).arg("--print-path").output() {
                Ok(o) if o.status.success() => {
                    let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    return std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p}: {e}"));
                }
                Ok(o) => {
                    last = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    break;
                }
                Err(_) => continue,
            }
        }
        panic!("the IFC4X3 schema is missing and could not be fetched: {last}\nrun `python tools/fetch_ifc4x3_schema.py`");
    })
}

#[test]
fn the_pinned_schema_is_the_expected_dev_build() {
    assert!(ifc4x3_exp().starts_with("SCHEMA IFC4X3_ADD2_DEV_20260526;"));
}
