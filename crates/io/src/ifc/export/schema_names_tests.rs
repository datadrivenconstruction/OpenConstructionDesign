// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The IFC names the exporter writes by hand are checked against the vendored IFC4X3_ADD2
//! EXPRESS schema: a name that is not an entity or a type of the schema fails here, not in a
//! viewer. IFC2X3 output (`ifc2x3.rs`) has its own schema and is left out.

use std::collections::BTreeSet;
use std::path::Path;

/// Names in the sources that are not IFC4X3 entities on purpose.
const ALLOWED: [&str; 5] = [
    "IFCREL",       // a prefix test (`starts_with`), not an entity
    "IFCDOORSTYLE", // the IFC2X3 spelling of the door type, written only for IFC2X3
    "IFCWINDOWSTYLE",
    "IFCDOORSTANDARDCASE", // IFC4 spellings the unit rescaler also meets in files it re-reads
    "IFCWINDOWSTANDARDCASE",
];

fn schema_text() -> &'static str {
    crate::ifc::schema_exp_test::ifc4x3_exp()
}

/// Upper-case names of every ENTITY and TYPE declared by the schema.
fn declared() -> BTreeSet<String> {
    schema_text()
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("ENTITY ").or_else(|| l.strip_prefix("TYPE "))?;
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
            Some(rest[..end].to_ascii_uppercase())
        })
        .collect()
}

/// Every `"IFCNAME"` literal of a source text (the whole literal is the name).
fn literals(src: &str) -> Vec<String> {
    let mut out = vec![];
    for part in src.split('"').skip(1).step_by(2) {
        let ok = part.len() > 3
            && part.starts_with("IFC")
            && part.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        if ok {
            out.push(part.to_string());
        }
    }
    out
}

#[test]
fn exported_ifc_names_exist_in_the_ifc4x3_schema() {
    let known = declared();
    assert!(known.len() > 1000 && known.contains("IFCWALL"), "{}", known.len());
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ifc/export");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .chain([dir.join("../export.rs")])
        .collect();
    files.sort();
    let mut seen = 0;
    let mut missing = vec![];
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "ifc2x3.rs" {
            continue;
        }
        let src = std::fs::read_to_string(&f).unwrap();
        // the unit tests inside a source file name things on purpose
        let code = src.split("
mod tests").next().unwrap_or("");
        for n in literals(code) {
            seen += 1;
            if !known.contains(&n) && !ALLOWED.contains(&n.as_str()) {
                missing.push(format!("{name}: {n}"));
            }
        }
    }
    assert!(seen > 300, "the scan found only {seen} names");
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "not in IFC4X3_ADD2: {missing:#?}");
}
