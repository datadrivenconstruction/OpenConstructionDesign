// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc part-stress <project> <question.json> [--picture <out.svg>]`: EXPERIMENTAL estimate of
//! stress and movement of one part. Switched off unless `DDC_EXPERIMENTAL` names it, and not in
//! the help: no engineer has checked it yet.

use std::path::PathBuf;

use ddc_calc::part_stress::{self, Ask, NOTE};
use ddc_fem::solid::{Ctl, Limits, Phase};
use serde_json::json;

use crate::{error_hint, export, guarded_in, load, progress, EXIT_FAILED, EXIT_OK};

pub const NAME: &str = "part-stress";
pub const SWITCH: &str = "DDC_EXPERIMENTAL";

#[derive(Clone, Debug, Default)]
pub struct Args {
    pub project: PathBuf,
    pub question: PathBuf,
    pub picture: Option<PathBuf>,
    pub force: bool,
}

/// The setting lists the experiments that are switched on, separated by commas.
fn switched_on(setting: Option<&str>) -> bool {
    setting.is_some_and(|s| s.split(',').any(|w| w.trim() == NAME))
}

pub fn parse(argv: &[std::ffi::OsString]) -> Result<(Args, bool, bool), String> {
    if !switched_on(std::env::var(SWITCH).ok().as_deref()) {
        return Err(format!(
            "{NAME} is an experiment and switched off. {NOTE} To try it set {SWITCH}={NAME}"
        ));
    }
    let (mut a, mut json, mut quiet) = (Args::default(), false, false);
    let mut files = vec![];
    let mut it = argv.iter();
    while let Some(w) = it.next() {
        match w.to_str() {
            Some("--json") => json = true,
            Some("--quiet") => quiet = true,
            Some("--force" | "--overwrite") => a.force = true,
            Some("--picture") => {
                let p = it.next().ok_or(format!("{NAME}: --picture needs a file name"))?;
                a.picture = Some(PathBuf::from(p));
            }
            Some(o) if o.starts_with("--") => return Err(format!("{NAME}: unknown option {o}")),
            _ => files.push(PathBuf::from(w)),
        }
    }
    let [project, question] = <[PathBuf; 2]>::try_from(files)
        .map_err(|_| format!("{NAME}: expected <project> <question.json>"))?;
    Ok((Args { project, question, ..a }, json, quiet))
}

fn phase(p: Phase) -> &'static str {
    match p {
        Phase::Points => "placing points",
        Phase::Inside => "filling the part",
        Phase::Cells => "building cells",
        Phase::Shapes => "improving cells",
        Phase::Matrix => "building equations",
        Phase::Solve => "solving",
        Phase::Stress => "reading stress",
    }
}

fn work(a: &Args, json: bool, quiet: bool) -> Result<String, String> {
    if let Some(p) = &a.picture {
        export::check_out(p, &[&a.project, &a.question])?;
        export::check_new(p, &[], a.force)?;
    }
    let text = std::fs::read_to_string(&a.question)
        .map_err(|e| format!("{}: {e}", a.question.display()))?;
    let v = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("{}: {e}", a.question.display()))?;
    let ask = Ask::from_json(&v)?;
    progress(quiet, &format!("opening {}", a.project.display()));
    let loaded = load::load(&a.project)?;
    let mut last = (None, 0);
    let mut report = |p: Phase, share: f64| {
        let tenth = (share * 10.0) as u32;
        if last != (Some(p), tenth) {
            last = (Some(p), tenth);
            progress(quiet, &format!("{} {} %", phase(p), tenth * 10));
        }
        true
    };
    let r = part_stress::run(&loaded.model, &ask, Limits::default(), &mut Ctl::new(&mut report))?;
    if let Some(p) = &a.picture {
        std::fs::write(p, r.picture()).map_err(|e| format!("{}: {e}", p.display()))?;
        progress(quiet, &format!("wrote {}", p.display()));
    }
    Ok(if json { serde_json::to_string_pretty(&r.to_json()).unwrap_or_default() } else { r.text() })
}

pub fn run(a: &Args, json: bool, quiet: bool) -> (String, i32) {
    match guarded_in(NAME, || work(a, json, quiet)) {
        Ok(text) => (text, EXIT_OK),
        Err(e) if json => (json!({ "error": e, "note": NOTE }).to_string(), EXIT_FAILED),
        Err(e) => {
            eprint!(
                "{}",
                error_hint(NAME, &e, "change the question or the project and run it again")
            );
            (String::new(), EXIT_FAILED)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_experiment_is_off_until_it_is_named() {
        assert!(!super::switched_on(None));
        assert!(!super::switched_on(Some("")));
        assert!(!super::switched_on(Some("1")));
        assert!(super::switched_on(Some("other, part-stress")));
    }
}
