// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc site <file> --out <out.ddc>`: GeoJSON or CityJSON site context into a project, converted
//! to the project's coordinate system, as one undo step.

use std::path::PathBuf;
use web_time::Instant;

use ddc_io::site::{import, Kind};
use serde_json::json;

use crate::{guarded, progress, Step, EXIT_FAILED, EXIT_OK, LOG_SCHEMA};

pub const USAGE: &str = "ddc site <file.geojson|file.city.json> --out <out.ddc> [--project <in.ddc>] [--crs <EPSG:n|project>]
         [--kind building|parcel|road|water|green|other] [--lod N] [--name <text>] [--height M] [--force] [--ignore-ai-access]
    Site context from GeoJSON (parcels, roads, footprints) or CityJSON 1.1/2.0 (LOD1/LOD2 buildings).
    Coordinates are converted to the project's system; a project without a base point gets the
    UTM zone of the data and a base point at the data. The layer is drawn grey in plan and 3D.
    A project whose assistant settings keep the terrain from the assistant and agents is not
    written; --ignore-ai-access, for a person at the command line, writes it all the same.
    Exit 0 saved, 2 nothing saved.
";

#[derive(Clone, Debug, Default)]
pub struct SiteArgs {
    pub file: PathBuf,
    pub project: Option<PathBuf>,
    pub out: PathBuf,
    pub force: bool,
    pub ignore_access: bool,
    pub opts: Option<import::Options>,
}

pub fn parse(argv: &[std::ffi::OsString]) -> Result<(SiteArgs, bool, bool), String> {
    let (mut a, mut json, mut quiet) = (SiteArgs::default(), false, false);
    let mut o = import::Options::default();
    let mut file = None;
    let mut out = None;
    let mut it = argv.iter().map(|w| w.to_string_lossy().into_owned());
    while let Some(w) = it.next() {
        let mut val = |k: &str| it.next().ok_or(format!("site: {k} needs a value"));
        match w.as_str() {
            "--json" => json = true,
            "--quiet" => quiet = true,
            "--force" => a.force = true,
            crate::IGNORE_ACCESS => a.ignore_access = true,
            "--out" => out = Some(PathBuf::from(val("--out")?)),
            "--project" => a.project = Some(PathBuf::from(val("--project")?)),
            "--crs" => o.crs = Some(val("--crs")?),
            "--name" => o.name = Some(val("--name")?),
            "--kind" => {
                let k = val("--kind")?;
                o.kind = Some(Kind::parse(&k).ok_or(format!("site: --kind {k}: building, parcel, road, water, green or other"))?);
            }
            "--lod" => o.lod = Some(num(&val("--lod")?, "--lod")?),
            "--height" => o.default_height = Some(num(&val("--height")?, "--height")?),
            f if f.starts_with("--") => return Err(format!("site: unknown option {f}")),
            _ if file.is_none() => file = Some(PathBuf::from(&w)),
            _ => return Err("site: too many arguments".into()),
        }
    }
    a.file = file.ok_or("site: missing file")?;
    a.out = out.ok_or("site: --out <out.ddc> is required")?;
    if a.project.as_ref().is_some_and(|p| *p == a.out) {
        return Err("site: --out must differ from --project".into());
    }
    a.opts = Some(o);
    Ok((a, json, quiet))
}

fn num(s: &str, k: &str) -> Result<f64, String> {
    // num-lint: a command-line argument, never typed into the UI
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(format!("site: {k} needs a number"))
}

fn write(a: &SiteArgs) -> Result<(Option<String>, Vec<String>, String), String> {
    if a.out.exists() && !a.force {
        return Err(format!("{} exists; choose a new name or add --force", a.out.display()));
    }
    let bytes = std::fs::read(&a.file).map_err(|e| format!("{}: {e}", a.file.display()))?;
    let name = a.file.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut loaded = match &a.project {
        Some(p) => crate::load::load(p)?,
        None => crate::load::Loaded::of(crate::new::fresh(1)?),
    };
    let opts = a.opts.clone().unwrap_or_default();
    let p = import::prepare(&bytes, &name, &opts, &loaded.model)?;
    let access = crate::access_of(&loaded.model, a.ignore_access)?;
    let work = ddc_model::tool_steps::ToolWork::begin(&loaded.model).map_err(|e| e.to_string())?;
    access.held(&mut loaded.model, |m| p.apply(m)).map_err(|e| e.to_string())?;
    work.end(&loaded.model, false).map_err(|e| e.to_string())?;
    let w = crate::run::save(&mut loaded.model, &a.out, a.force)?;
    let c = &p.counts;
    let text = format!(
        "{}: {} items ({} buildings, {} parcels, {} roads), {} -> {}",
        p.name,
        p.counts.total(),
        c.building,
        c.parcel,
        c.road,
        if p.src_crs.is_empty() { "-" } else { &p.src_crs },
        if p.project_crs.is_empty() { "-" } else { &p.project_crs },
    );
    let mut warnings = w;
    warnings.extend(p.notes.iter().cloned());
    if p.no_height > 0 {
        warnings.push(format!("{} buildings have no height and stay footprints (use --height)", p.no_height));
    }
    Ok((Some(a.out.to_string_lossy().into_owned()), warnings, text))
}

pub fn run(a: &SiteArgs, json_out: bool, quiet: bool) -> (String, i32) {
    let t = Instant::now();
    progress(quiet, &format!("reading {}", a.file.display()));
    let r = guarded(|| write(a));
    let (summary, step) = match r {
        Ok((out, w, text)) => (text, Step::pass("site", t, out, w)),
        Err(e) => (String::new(), Step::fail("site", t, e)),
    };
    let code = if step.ok { EXIT_OK } else { EXIT_FAILED };
    if json_out {
        let j = json!({
            "schema": LOG_SCHEMA, "command": "site", "exit": code, "out": a.out.to_string_lossy(),
            "summary": summary, "steps": [step.to_json()],
        });
        return (j.to_string(), code);
    }
    match &step.error {
        Some(e) => (crate::error_line("site", e), code),
        None => (format!("ok: {summary}, saved {}\n", a.out.display()), code),
    }
}
