// SPDX-License-Identifier: AGPL-3.0-only
//! Files of other publishers that tests read and the repository does not hold (tools/net_files.txt), among
//! them the IFC4X3 EXPRESS schema (CC BY-ND 4.0). Tests never fetch them: a missing file fails the test.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const LIST: &str = include_str!("../../../../tools/net_files.txt");
const SCHEMA: &str = "IFC4X3_ADD2_DEV_20260526.exp";

/// The listed file whose url ends with `url`, from `$DDC_NET_CACHE`, else `.net-cache` of the repository,
/// else `other`; only with the listed SHA-256.
pub(crate) fn net_file(url: &str, other: &[PathBuf]) -> Result<Vec<u8>, String> {
    let sha = LIST
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|w| w.last().is_some_and(|u| u.ends_with(url)))
        .map(|w| w[1])
        .ok_or(format!("{url} is not listed in tools/net_files.txt"))?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::var_os("DDC_NET_CACHE").map_or(root.join(".net-cache"), PathBuf::from);
    let mut why = String::from("missing");
    for p in [dir.join(sha)].iter().chain(other) {
        let Ok(b) = std::fs::read(p) else { continue };
        if Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect::<String>() == sha {
            return Ok(b);
        }
        why = format!("damaged ({} has another sha256)", p.display());
    }
    Err(format!("{why}: {url}, looked for in {}\nfetch it first: python tools/net_files.py fill .net-cache tests", dir.display()))
}

/// Text of the pinned schema; `$DDC_IFC4X3_EXP` and `crates/io/data/ifc/` (tools/fetch_ifc4x3_schema.py) count too.
pub(crate) fn ifc4x3_exp() -> &'static str {
    static EXP: OnceLock<Result<String, String>> = OnceLock::new();
    let r = EXP.get_or_init(|| {
        let kept = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/ifc").join(SCHEMA);
        let other: Vec<_> = std::env::var_os("DDC_IFC4X3_EXP").map(PathBuf::from).into_iter().chain([kept]).collect();
        String::from_utf8(net_file(SCHEMA, &other)?).map_err(|e| e.to_string())
    });
    r.as_ref().unwrap_or_else(|e| panic!("IFC4X3 schema file {e}"))
}

#[test]
fn a_file_that_is_not_there_is_named_with_the_command_that_fetches_it() {
    let e = net_file("no/such/file", &[]).unwrap_err();
    assert!(e.contains("not listed"), "{e}");
    let wrong = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    match net_file(SCHEMA, &[wrong]) {
        Ok(b) => assert!(b.starts_with(b"SCHEMA IFC4X3")),
        Err(e) => assert!(e.starts_with("damaged") && e.contains("tools/net_files.py fill"), "{e}"),
    }
}

#[test]
fn the_pinned_schema_is_the_expected_dev_build() {
    assert!(ifc4x3_exp().starts_with("SCHEMA IFC4X3_ADD2_DEV_20260526;"));
}
