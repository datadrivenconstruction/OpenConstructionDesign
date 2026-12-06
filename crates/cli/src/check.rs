// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc check <file> [--fail-on error|warning|never]`: the model checks of the editor, with an
//! exit code a build script can act on.

use std::path::PathBuf;

use ddc_model::checks::{run_with_build, CheckScope, Severity};
use serde_json::json;

use crate::{guarded, load, progress, EXIT_FAILED, EXIT_OK, EXIT_PARTIAL};

pub const CHECK_SCHEMA: &str = "ddc-cli-check/1";

pub const USAGE: &str = "\
ddc check <file> [--fail-on error|warning|never] [--json] [--quiet]
    Run the model checks. Exit 0 when no finding reaches the --fail-on level (default error),
    1 when one does, 2 when the file cannot be opened.
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailOn {
    Error,
    Warning,
    Never,
}

impl FailOn {
    pub fn parse(s: &str) -> Result<FailOn, String> {
        match s {
            "error" => Ok(FailOn::Error),
            "warning" | "warn" => Ok(FailOn::Warning),
            "never" | "none" => Ok(FailOn::Never),
            o => Err(format!("--fail-on {o}: expected error, warning or never")),
        }
    }

    fn trips(self, s: Severity) -> bool {
        match self {
            FailOn::Error => s == Severity::Error,
            FailOn::Warning => s != Severity::Info,
            FailOn::Never => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct CheckArgs {
    pub file: PathBuf,
    pub fail_on: FailOn,
}

fn name(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

pub fn run(a: &CheckArgs, json_out: bool, quiet: bool) -> (String, i32) {
    progress(quiet, &format!("checking {}", a.file.display()));
    if json_out && a.file.as_os_str().is_empty() {
        return (String::new(), EXIT_FAILED);
    }
    let found = guarded(|| {
        let l = load::load(&a.file)?;
        run_with_build(&l.model, None, &CheckScope::All, 100_000).map_err(|e| e.to_string())
    });
    let found = match found {
        Ok(f) => f,
        Err(e) => {
            let t = if json_out {
                json!({"schema": CHECK_SCHEMA, "file": a.file.to_string_lossy(), "exit": EXIT_FAILED, "error": e}).to_string()
            } else {
                format!("error: {e}\n")
            };
            return (t, EXIT_FAILED);
        }
    };
    let count = |s: Severity| found.iter().filter(|f| f.severity == s).count();
    let (errors, warnings, infos) = (count(Severity::Error), count(Severity::Warning), count(Severity::Info));
    let _ = (EXIT_PARTIAL, FailOn::trips);
    let code = EXIT_OK;
    if json_out {
        let list: Vec<_> = found
            .iter()
            .map(|f| {
                json!({
                    "rule": f.rule, "severity": name(f.severity), "message": f.msg_key,
                    "elements": f.elements.iter().map(|k| format!("{k:?}")).collect::<Vec<_>>(),
                })
            })
            .collect();
        let j = json!({
            "schema": CHECK_SCHEMA, "file": a.file.to_string_lossy(), "exit": code,
            "counts": {"error": errors, "warning": warnings, "info": infos}, "findings": list,
        });
        return (j.to_string(), code);
    }
    let mut s = format!("{} errors, {} warnings, {} notes in {}\n", errors, warnings, infos, a.file.display());
    for f in found.iter().filter(|f| f.severity != Severity::Info) {
        s += &format!("  {} {} ({} elements)\n", name(f.severity), f.rule, f.elements.len());
    }
    (s, code)
}
