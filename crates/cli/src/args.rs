// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Argument parsing by hand: the command set is small and fixed.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::export::Format;

#[derive(Debug)]
pub enum Cmd {
    Help,
    /// The help of one command.
    Usage(String),
    Version,
    Open {
        file: PathBuf,
        exports: Vec<(Format, PathBuf)>,
        force: bool,
    },
    Info {
        file: PathBuf,
        verify: bool,
    },
    Check(crate::check::CheckArgs),
    IfcDiff {
        a: PathBuf,
        b: PathBuf,
    },
    Replay {
        from: PathBuf,
        into: PathBuf,
        after: i64,
        ignore_access: bool,
    },
    Batch {
        jobs: PathBuf,
        force: bool,
    },
    Run(crate::run::RunArgs),
    New(crate::new::NewArgs),
    FamilyExport(crate::family_export::Args),
    #[cfg(feature = "link")]
    Gen(crate::gen::GenArgs),
    #[cfg(feature = "link")]
    Publish(crate::publish::Args),
    AiProfile(crate::ai_profile::Args),
    Deliver(crate::deliver::Args),
    Site(crate::site::SiteArgs),
    Material(crate::material::Args),
    #[cfg(feature = "ai")]
    Ai(crate::ai::AiArgs),
    #[cfg(feature = "ai")]
    Tool(crate::tool::ToolArgs),
    #[cfg(feature = "ai")]
    Serve(crate::serve::ServeArgs),
    #[cfg(feature = "ai")]
    AiPhoto(crate::ai_photo::Args),
    #[cfg(feature = "ai")]
    Mcp(crate::mcp::McpArgs),
    #[cfg(feature = "ai")]
    Render(crate::render::Args),
}

#[derive(Debug)]
pub struct Parsed {
    pub cmd: Cmd,
    pub json: bool,
    pub quiet: bool,
}

pub fn parse(argv: &[OsString]) -> Result<Parsed, String> {
    // commands with their own options parse the rest themselves
    let asks_help = argv.get(1..).unwrap_or_default().iter().any(|w| w == "--help" || w == "-h");
    match argv.first().and_then(|a| a.to_str()) {
        Some("guide") => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::GUIDE.into()), json: false, quiet: false });
        }
        Some("deliver") if asks_help => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::deliver::USAGE.into()), json: false, quiet: false });
        }
        Some("deliver") => {
            let (a, json, quiet) = crate::deliver::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::Deliver(a), json, quiet });
        }
        #[cfg(feature = "ai")]
        Some("render") if asks_help => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::render::USAGE.into()), json: false, quiet: false });
        }
        #[cfg(feature = "ai")]
        Some("render") => {
            let (a, json, quiet) = crate::render::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::Render(a), json, quiet });
        }
        #[cfg(feature = "ai")]
        Some("mcp") if asks_help => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::mcp::USAGE.into()), json: false, quiet: false });
        }
        #[cfg(feature = "ai")]
        Some("mcp") => {
            let (a, json, quiet) = crate::mcp::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::Mcp(a), json, quiet });
        }
        Some("ai-profile") if asks_help => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::ai_profile::USAGE.into()), json: false, quiet: false });
        }
        Some("check") if asks_help => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::check::USAGE.into()), json: false, quiet: false });
        }
        Some(c) if asks_help && crate::help_of(c).is_some() && !matches!(c, "ai" | "tool") => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::help_of(c).unwrap_or_default()), json: false, quiet: false });
        }
        Some("site") if !asks_help => {
            let (a, json, quiet) = crate::site::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::Site(a), json, quiet });
        }
        Some("material") if !asks_help => {
            let (a, json, quiet) = crate::material::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::Material(a), json, quiet });
        }
        Some("ai-profile") => {
            let (a, json, quiet) = crate::ai_profile::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::AiProfile(a), json, quiet });
        }
        #[cfg(feature = "ai")]
        Some("ai") if argv[1..].iter().any(|w| w == "--help" || w == "-h") => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::ai::USAGE.into()), json: false, quiet: false });
        }
        #[cfg(feature = "ai")]
        Some("ai") => {
            let (a, json, quiet) = crate::ai::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::Ai(a), json, quiet });
        }
        #[cfg(feature = "ai")]
        Some("tool") if argv.get(1).is_some_and(|w| w == "serve") => {
            if asks_help {
                return Ok(Parsed { cmd: Cmd::Usage(crate::serve::USAGE.into()), json: false, quiet: false });
            }
            return Ok(Parsed { cmd: Cmd::Serve(crate::serve::parse(&argv[2..])?), json: true, quiet: true });
        }
        #[cfg(feature = "ai")]
        Some("tool") if argv[1..].iter().any(|w| w == "--help" || w == "-h") => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::tool::USAGE.into()), json: false, quiet: false });
        }
        #[cfg(feature = "ai")]
        Some("tool") => {
            let (a, json, quiet, _) = crate::tool::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::Tool(a), json, quiet });
        }
        #[cfg(feature = "ai")]
        Some("ai-photo") if asks_help => {
            return Ok(Parsed { cmd: Cmd::Usage(crate::ai_photo::USAGE.into()), json: false, quiet: false });
        }
        #[cfg(feature = "ai")]
        Some("ai-photo") => {
            let (a, json, quiet) = crate::ai_photo::parse(&argv[1..])?;
            return Ok(Parsed { cmd: Cmd::AiPhoto(a), json, quiet });
        }
        #[cfg(not(feature = "ai"))]
        Some("render") => return Err("render: this build cannot draw pictures (build with --features ai)".into()),
        #[cfg(not(feature = "ai"))]
        Some("mcp") => return Err("mcp: this build has no assistant tools (build with --features ai)".into()),
        #[cfg(not(feature = "ai"))]
        Some("tool") => return Err("tool: this build has no assistant tools (build with --features ai)".into()),
        #[cfg(not(feature = "ai"))]
        Some("ai") => return Err("ai: this build has no assistant (build with --features ai)".into()),
        _ => {}
    }
    let (mut json, mut quiet) = (false, false);
    let mut pos: Vec<OsString> = vec![];
    let mut exports = vec![];
    let (mut out, mut level, mut allow_many) = (None, None, false);
    let mut motion = false;
    let mut pictures = false;
    let mut max_ops = None;
    let (mut brief, mut force, mut allow_unreviewed) = (None, false, false);
    let (mut in_place, mut verify) = (false, false);
    let mut metrics = None;
    let (mut sheets, mut ifc, mut qto) = (false, false, false);
    let mut kv: Vec<(String, String)> = vec![];
    let mut params = vec![];
    let (mut levels, mut fresh) = (None, false);
    let (mut update, mut append, mut keep_done) = (false, false, false);
    let mut ignore_access = false;
    let mut fail_on = crate::check::FailOn::Error;
    let mut after = 0i64;
    let mut it = argv.iter();
    while let Some(a) = it.next() {
        match a.to_str().unwrap_or_default() {
            "--json" => json = true,
            "--quiet" | "-q" => quiet = true,
            "--help" | "-h" => {
                return Ok(Parsed {
                    cmd: Cmd::Help,
                    json,
                    quiet,
                })
            }
            "--version" | "-V" => {
                return Ok(Parsed {
                    cmd: Cmd::Version,
                    json,
                    quiet,
                })
            }
            "--export" => {
                let need = "--export needs a format and an output path";
                let f = it.next().ok_or(need)?.to_string_lossy();
                let o = it.next().ok_or(need)?;
                exports.push((Format::parse(&f)?, PathBuf::from(o)));
            }
            "--out" | "-o" => out = Some(PathBuf::from(it.next().ok_or("--out needs a file")?)),
            "--level" => level = Some(it.next().ok_or("--level needs a name")?.to_string_lossy().into_owned()),
            "--fail-on" => fail_on = crate::check::FailOn::parse(&it.next().ok_or("--fail-on needs error, warning or never")?.to_string_lossy())?,
            "--allow-many" => allow_many = true,
            "--motion" => motion = true,
            "--pictures" => pictures = true,
            "--max-ops" => {
                let hard = ddc_script::OPS_HARD;
                let v = it.next().ok_or(format!("--max-ops needs a number from 1 to {hard}"))?.to_string_lossy().into_owned();
                let n = v.parse::<u64>().ok().filter(|n| (1..=hard).contains(n));
                max_ops = Some(n.ok_or(format!("--max-ops {v}: expected a number from 1 to {hard}"))?);
            }
            "--after" => {
                let v = it.next().ok_or("--after needs a journal seq")?.to_string_lossy().into_owned();
                after = v.parse::<i64>().ok().filter(|n| *n >= 0).ok_or(format!("--after {v}: expected a journal seq (0 or more)"))?;
            }
            "--verify" => verify = true,
            "--new" => fresh = true,
            "--update" => update = true,
            "--append" => append = true,
            "--keep-done" => keep_done = true,
            crate::IGNORE_ACCESS => ignore_access = true,
            "--levels" => {
                let v = it.next().ok_or("--levels needs a number")?.to_string_lossy().into_owned();
                let n = v.parse::<u32>().ok().filter(|n| (1..=crate::new::MAX_LEVELS).contains(n));
                levels = Some(n.ok_or(format!("--levels {v}: expected 1 to {}", crate::new::MAX_LEVELS))?);
            }
            "--brief" => brief = Some(PathBuf::from(it.next().ok_or("--brief needs a file")?)),
            "--metrics" => metrics = Some(PathBuf::from(it.next().ok_or("--metrics needs a file")?)),
            "--force" | "--overwrite" => force = true,
            "--allow-unreviewed" => allow_unreviewed = true,
            "--in-place" => in_place = true,
            "--sheets" => sheets = true,
            "--qto" => qto = true,
            "--auto-sheets" => crate::export::AUTO_SHEETS.store(true, std::sync::atomic::Ordering::Relaxed),
            "--phase" => {
                let v = it.next().ok_or("--phase needs existing, new, current or a phase name")?.to_string_lossy().into_owned();
                *crate::load::PHASE.lock().map_err(|e| e.to_string())? = Some(v);
            }
            "--view" => {
                let v = it.next().ok_or("--view needs plan:<level name>")?.to_string_lossy().into_owned();
                let l = crate::export::parse_view(&v)?;
                *crate::export::VIEW_LEVEL.lock().map_err(|e| e.to_string())? = Some(l);
            }
            "--units" => {
                let v = it.next().ok_or("--units needs imperial or metric")?.to_string_lossy().into_owned();
                *crate::export::UNITS_ARG.lock().map_err(|e| e.to_string())? = Some(crate::export::parse_units(&v)?);
            }
            "--crs" => {
                let v = it.next().ok_or("--crs needs AUTHORITY:CODE, for example EPSG:25832")?.to_string_lossy().into_owned();
                if !ddc_model::crs_code_valid(&v) {
                    return Err(format!("--crs {v}: expected AUTHORITY:CODE, for example EPSG:25832"));
                }
                *crate::export::CRS_CODE.lock().map_err(|e| e.to_string())? = Some(v);
            }
            "--ifc" => ifc = true,
            o @ ("--parent" | "--depth" | "--name" | "--author" | "--message" | "--project-id" | "--erp-url" | "--revision-id"
            | "--created-at" | "--imported-from") => {
                let v = it.next().ok_or(format!("{o} needs a value"))?.to_string_lossy().into_owned();
                kv.push((o[2..].to_string(), v));
            }
            "--param" => {
                let v = it.next().ok_or("--param needs name=value")?.to_string_lossy();
                let (k, v) = v.split_once('=').ok_or("--param needs name=value")?;
                params.push((k.to_string(), v.to_string()));
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ => pos.push(a.clone()),
        }
    }
    let Some(name) = pos.first().map(|p| p.to_string_lossy().into_owned()) else {
        return Ok(Parsed {
            cmd: Cmd::Help,
            json,
            quiet,
        });
    };
    let one = |what: &str| -> Result<PathBuf, String> {
        match &pos[1..] {
            [p] => Ok(PathBuf::from(p)),
            [] => Err(format!("{name}: missing {what}")),
            _ => Err(format!("{name}: too many arguments")),
        }
    };
    let no_export = || {
        if exports.is_empty() {
            Ok(())
        } else {
            Err(format!("{name}: --export is only for open"))
        }
    };
    let cmd = match name.as_str() {
        "open" => {
            let file = one("file")?;
            if exports.is_empty() {
                return Err("open: at least one --export <fmt> <out> is required".into());
            }
            Cmd::Open { file, exports, force }
        }
        "info" => {
            no_export()?;
            Cmd::Info { file: one("file")?, verify }
        }
        "check" => {
            no_export()?;
            Cmd::Check(crate::check::CheckArgs { file: one("file")?, fail_on, motion, pictures })
        }
        "ifc-diff" => {
            no_export()?;
            match &pos[1..] {
                [a, b] => Cmd::IfcDiff { a: PathBuf::from(a), b: PathBuf::from(b) },
                _ => return Err("ifc-diff: expected <a.ifc> <b.ifc>".into()),
            }
        }
        "replay" => {
            no_export()?;
            match &pos[1..] {
                [a, b] => Cmd::Replay { from: PathBuf::from(a), into: PathBuf::from(b), after, ignore_access },
                _ => return Err("replay: expected <from.ddc> <into.ddc>".into()),
            }
        }
        "batch" => {
            no_export()?;
            Cmd::Batch {
                jobs: one("jobs file")?,
                force,
            }
        }
        "new" => {
            no_export()?;
            Cmd::New(crate::new::NewArgs { out: one("output file")?, levels: levels.unwrap_or(1), force })
        }
        "family-export" => {
            no_export()?;
            match &pos[1..] {
                [f, o] => Cmd::FamilyExport(crate::family_export::Args {
                    family: PathBuf::from(f),
                    out: PathBuf::from(o),
                    ty: kv.iter().find(|(k, _)| k == "name").map(|(_, v)| v.clone()),
                    force,
                }),
                _ => return Err("family-export: expected <family.ddcf> <out.glb|out.step>".into()),
            }
        }
        "run" => {
            let (project, scripts) = match &pos[1..] {
                [scripts @ ..] if fresh && !scripts.is_empty() => (None, scripts),
                [project, scripts @ ..] if !fresh && !scripts.is_empty() => (Some(PathBuf::from(project)), scripts),
                _ => return Err("run: expected <project> <script.lua>..., or --new <script.lua>...".into()),
            };
            let scripts: Vec<PathBuf> = scripts.iter().map(PathBuf::from).collect();
            if fresh && scripts.iter().any(|p| matches!(crate::load::ext_of(p).as_str(), "ddc" | "ifc" | "ifczip" | "rvt")) {
                return Err("run --new: give only scripts, the project is made fresh".into());
            }
            let mut names = std::collections::BTreeSet::new();
            if let Some(p) = scripts.iter().find(|p| !names.insert(crate::run::recipe_name(p))) {
                return Err(format!("run: two scripts share the file name of {}: rename one", p.display()));
            }
            if levels.is_some() && project.is_some() {
                return Err("run: --levels is only for --new".into());
            }
            Cmd::Run(crate::run::RunArgs {
                project,
                scripts,
                out: (out.ok_or("run: --out <new file> is required")?),
                params,
                level,
                allow_many,
                max_ops,
                levels: levels.unwrap_or(1),
                force,
                update,
                append,
                keep_done,
                ignore_access,
            })
        }
        "gen" => {
            if pos.len() > 1 {
                return Err("gen: unexpected argument, use --brief <file> --out <model.ddc>".into());
            }
            #[cfg(feature = "link")]
            {
                Cmd::Gen(crate::gen::GenArgs {
                    brief: brief.ok_or("gen: --brief <brief.json> is required")?,
                    out: out.ok_or("gen: --out <model.ddc> is required")?,
                    force,
                    metrics,
                })
            }
            #[cfg(not(feature = "link"))]
            {
                let _ = (&brief, force, &metrics);
                return Err("gen: needs the ERP link, which this build leaves out; rebuild with `cargo build -p ddc-cli --features link`".into());
            }
        }
        "publish" => {
            #[cfg(feature = "link")]
            {
                let get = |k: &str| kv.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.clone());
                Cmd::Publish(crate::publish::Args {
                    file: one("file.ddc")?,
                    out: out.ok_or("publish: --out <rev.ddcrev> is required")?,
                    parent: get("parent").map(PathBuf::from),
                    sheets,
                    ifc,
                    qto,
                    force,
                    allow_unreviewed,
                    in_place,
                    depth: get("depth"),
                    name: get("name"),
                    author: get("author"),
                    message: get("message"),
                    project_id: get("project-id"),
                    erp_url: get("erp-url"),
                    brief,
                    imported_from: get("imported-from"),
                    revision_id: get("revision-id"),
                    created_at: get("created-at"),
                })
            }
            #[cfg(not(feature = "link"))]
            {
                let _ = (&brief, force, allow_unreviewed, in_place, sheets, ifc, qto, &kv);
                return Err("publish: needs the ERP link, which this build leaves out; rebuild with `cargo build -p ddc-cli --features link`".into());
            }
        }
        other => return Err(format!("unknown command '{other}'")),
    };
    Ok(Parsed { cmd, json, quiet })
}
