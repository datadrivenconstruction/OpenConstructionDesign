// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc check <file> [--fail-on error|warning|never]`: the model checks of the editor, with an
//! exit code a build script can act on.

use std::path::{Path, PathBuf};

use ddc_model::checks::{run_with_build, CheckScope, Severity};
use ddc_model::Model;
use serde_json::json;

use crate::{guarded, load, progress, EXIT_FAILED, EXIT_OK, EXIT_PARTIAL};

pub const CHECK_SCHEMA: &str = "ddc-cli-check/1";

pub const USAGE: &str = "\
ddc check <file> [--fail-on error|warning|never] [--motion] [--pictures] [--json] [--quiet]
    Run the model checks. Exit 0 when no finding reaches the --fail-on level (default error),
    1 when one does, 2 when the file cannot be opened. --motion follows doors and other
    jointed parts over their travel; without it they are listed as not checked.
    --pictures also draws 3D and every plan into a temporary folder and lists them: rules do not
    see everything, so look before calling a model right.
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
    pub motion: bool,
    pub pictures: bool,
}

fn name(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

/// (part, reason) of every part whose movement was not checked; read from the model, so no cap cuts it.
fn motion_parts(m: &Model) -> Result<Vec<(String, &'static str)>, String> {
    let list = m.swing_unchecked().map_err(|e| e.to_string())?;
    Ok(list
        .iter()
        .map(|u| {
            let why = if u.unbounded {
                "its formula gives no bound on the travel"
            } else {
                "the clash check covers the drawn position only"
            };
            (format!("comp #{}", u.comp), why)
        })
        .collect())
}

/// (part, how far it gets, what it meets) of every checked part that is in something's way.
fn motion_blocked(m: &Model) -> Result<Vec<(String, String, Vec<String>)>, String> {
    let list = m.swing_blocked().map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .map(|b| (format!("comp #{}", b.comp), b.note, b.meets.iter().map(|k| format!("{} #{}", k.0, k.1)).collect()))
        .collect())
}

fn follow(m: &Model, quiet: bool) -> Result<(), String> {
    let mark = m.swing_mark().map_err(|e| e.to_string())?;
    let found = m.swing_input(None).map_err(|e| e.to_string())?.run(&|done, total| {
        if done % 50 == 0 || done == total {
            progress(quiet, &format!("movement {done}/{total}"));
        }
        true
    });
    m.swing_checked(mark, &found);
    Ok(())
}

fn motion_lines(parts: &[(String, &'static str)]) -> String {
    if parts.is_empty() {
        return String::new();
    }
    let mut s = format!("motion not checked: {} parts\n", parts.len());
    for (p, why) in parts {
        s += &format!("  {p}: {why}\n");
    }
    s
}

pub(crate) fn look(project: &Path) -> (Vec<PathBuf>, Vec<String>) {
    #[cfg(feature = "ai")]
    {
        let name = project.file_stem().unwrap_or_default().to_string_lossy();
        crate::render::all_views(project, &crate::render::look_dir(&name)).unwrap_or_else(|e| (vec![], vec![e]))
    }
    #[cfg(not(feature = "ai"))]
    {
        let _ = project;
        (vec![], vec!["this build cannot draw pictures".into()])
    }
}

pub fn run(a: &CheckArgs, json_out: bool, quiet: bool) -> (String, i32) {
    progress(quiet, &format!("checking {}", a.file.display()));
    let found = guarded(|| {
        let l = load::load(&a.file)?;
        if a.motion {
            follow(&l.model, quiet)?;
        }
        let found = run_with_build(&l.model, None, &CheckScope::All, 100_000).map_err(|e| e.to_string())?;
        Ok((found, motion_parts(&l.model)?, motion_blocked(&l.model)?))
    });
    let (found, motion, blocked) = match found {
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
    let code = if found.iter().any(|f| a.fail_on.trips(f.severity)) { EXIT_PARTIAL } else { EXIT_OK };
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
        let mut j = json!({
            "schema": CHECK_SCHEMA, "file": a.file.to_string_lossy(), "exit": code,
            "counts": {"error": errors, "warning": warnings, "info": infos}, "findings": list,
        });
        if a.pictures {
            let (made, not_drawn) = look(&a.file);
            j["pictures"] = made.iter().map(|p| json!(p.to_string_lossy())).collect();
            j["not_drawn"] = not_drawn.into();
        }
        if !motion.is_empty() {
            j["motion_not_checked"] = motion.iter().map(|(part, reason)| json!({"part": part, "reason": reason})).collect();
        }
        if !blocked.is_empty() {
            j["motion_blocked"] = blocked.iter().map(|(part, reaches, meets)| json!({"part": part, "reaches": reaches, "meets": meets})).collect();
        }
        return (j.to_string(), code);
    }
    let mut s = format!("{} errors, {} warnings, {} notes in {}\n", errors, warnings, infos, a.file.display());
    for f in found.iter().filter(|f| f.severity != Severity::Info) {
        s += &format!("  {} {} ({} elements)\n", name(f.severity), f.rule, f.elements.len());
    }
    for (part, reaches, meets) in &blocked {
        s += &format!("movement blocked: {part} reaches {reaches}, meets {}\n", meets.join(", "));
    }
    s += &motion_lines(&motion);
    if a.pictures {
        let (made, not_drawn) = look(&a.file);
        s += "open these pictures and look:\n";
        for p in &made {
            s += &format!("  {}\n", p.display());
        }
        for e in &not_drawn {
            s += &format!("not drawn: {e}\n");
        }
    }
    (s, code)
}

#[cfg(test)]
mod motion_tests {
    use super::*;

    #[test]
    fn check_says_which_moving_part_was_not_checked() {
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let level = m.add_level("M0", 0.0).unwrap();
        let fam = m.load_family("ddcf 4\nfamily Flap\nextrude Leaf rect(0, 0, 900mm, 40mm) z(10mm, 2100mm)\njoint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)\ntype \"Standard\"\n").unwrap();
        let ty = m.comp_types(fam).unwrap()[0].0;
        let id = m.add_component(&ddc_model::CompSpec::at(level, ty, 0.0, 0.0)).unwrap();
        let text = motion_lines(&motion_parts(&m).unwrap());
        assert!(text.starts_with("motion not checked: 1 parts") && text.contains(&format!("comp #{id}")), "{text}");
    }
}
