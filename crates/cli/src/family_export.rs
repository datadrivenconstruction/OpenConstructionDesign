// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc family-export <family.ddcf> <out.glb|out.step|out.stp> [--name <type>] [--force]`: the 3D
//! body of one family type as glTF binary (PBR materials, parameters in extras) or STEP AP242.

use std::path::PathBuf;

use serde_json::json;

use crate::{EXIT_FAILED, EXIT_OK, LOG_SCHEMA};

#[derive(Debug, Clone, PartialEq)]
pub struct Args {
    pub family: PathBuf,
    pub out: PathBuf,
    pub ty: Option<String>,
    pub force: bool,
}

fn write(a: &Args) -> Result<(usize, String, Vec<String>), String> {
    if a.out.exists() && !a.force {
        return Err(format!("{} exists: use --force to overwrite", a.out.display()));
    }
    let ext = a.out.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let text = std::fs::read_to_string(&a.family).map_err(|e| format!("{}: {e}", a.family.display()))?;
    // a family file may hold several families split by a `---` line: the first one is written
    let def = text.trim_start_matches('\u{feff}').split("\n---").next().unwrap_or("").trim_start_matches("---");
    let f = ddc_geom::component::Family::parse(def).map_err(|e| format!("{}: {e}", a.family.display()))?;
    let mut faceted = vec![];
    let bytes = match ext.as_str() {
        "glb" => ddc_io::family_export::glb(&f, a.ty.as_deref())?,
        "step" | "stp" => {
            let (text, notes) = ddc_io::family_export::step_with_notes(
                &f,
                a.ty.as_deref(),
                ddc_io::step::write::Schema::Ap242,
                ddc_io::meshx::Units::Millimetre,
            )?;
            faceted = notes;
            text.into_bytes()
        }
        e => return Err(format!("{}: expected .glb, .step or .stp, got .{e}", a.out.display())),
    };
    ddc_io::fsutil::replace_durably_bytes(&a.out, &bytes).map_err(|e| format!("{}: {e}", a.out.display()))?;
    Ok((bytes.len(), f.name, faceted))
}

/// Returns (stdout text, exit code): 0 written, 2 nothing written.
pub fn run(a: &Args, json_out: bool) -> (String, i32) {
    let r = crate::guarded_in("family-export", || write(a));
    let code = if r.is_ok() { EXIT_OK } else { EXIT_FAILED };
    match (r, json_out) {
        (Ok((n, name, faceted)), true) => (
            json!({"schema": LOG_SCHEMA, "command": "family-export", "exit": code, "family": name,
                   "out": a.out.to_string_lossy(), "bytes": n, "faceted": faceted})
            .to_string(),
            code,
        ),
        (Ok((n, name, faceted)), false) => {
            let notes: String = faceted.iter().map(|l| format!("note: {l}\n")).collect();
            (format!("ok: {name}, {n} bytes, saved {}\n{notes}", a.out.display()), code)
        }
        (Err(e), true) => (
            json!({"schema": LOG_SCHEMA, "command": "family-export", "exit": code, "error": e}).to_string(),
            code,
        ),
        (Err(e), false) => (crate::error_line("family-export", &e), code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_glb_and_step_and_refuses_overwrite_and_other_extensions() {
        let d = std::env::temp_dir().join(format!("ddc_fam_export_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("crate.ddcf");
        std::fs::write(&src, "family Crate\ncategory generic\nparam W length type 1000mm\nextrude Box rect(0, 0, W, 500mm) z(0, 300mm)\n").unwrap();
        let a = |o: &str, force| Args { family: src.clone(), out: d.join(o), ty: None, force };
        for o in ["c.glb", "c.step"] {
            let (t, code) = run(&a(o, false), false);
            assert_eq!(code, EXIT_OK, "{t}");
        }
        assert_eq!(&std::fs::read(d.join("c.glb")).unwrap()[..4], b"glTF");
        assert!(std::fs::read_to_string(d.join("c.step")).unwrap().starts_with("ISO-10303-21"));
        assert_eq!(run(&a("c.glb", false), false).1, EXIT_FAILED);
        assert_eq!(run(&a("c.glb", true), false).1, EXIT_OK);
        let (t, code) = run(&a("c.obj", false), false);
        assert_eq!(code, EXIT_FAILED);
        assert!(t.contains(".glb"), "{t}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
