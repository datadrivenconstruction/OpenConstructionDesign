// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc material <file> [<name> ...]`: the pictures of a material without the window. Without a
//! change it lists the slots.

use std::path::PathBuf;
use web_time::Instant;

use ddc_model::{MaterialTexture, Model, SurfaceMap, TextureSource};
use serde_json::json;

use crate::{guarded, progress, Step, EXIT_FAILED, EXIT_OK, LOG_SCHEMA};

pub const USAGE: &str = "ddc material <file> [<name> --out <out.ddc>] [--texture builtin:KEY|file:PATH|embed:PATH|none]
         [--size M] [--rotation DEG] [--normal PATH|none] [--rough PATH|none] [--tone PATH|none] [--tone-size M] [--force]
    Pictures of one material, saved to a new file. --size is one repeat of the texture, metres;
    --tone is a second colour layer over it repeating every --tone-size metres (1..2000): streaks
    and drifts of a wide wall, white leaving the colour as it is. Without a name: lists the
    materials that have pictures. Exit 0 done, 2 nothing saved.
";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub name: Option<String>,
    pub out: Option<PathBuf>,
    pub force: bool,
    pub texture: Option<String>,
    pub size: Option<f64>,
    pub rotation: Option<f64>,
    pub maps: Vec<(SurfaceMap, String)>,
    pub tone_size: Option<f64>,
}

impl Args {
    fn changes(&self) -> bool {
        self.texture.is_some() || self.size.is_some() || self.rotation.is_some() || !self.maps.is_empty() || self.tone_size.is_some()
    }
}

pub fn parse(argv: &[std::ffi::OsString]) -> Result<(Args, bool, bool), String> {
    let (mut a, mut json, mut quiet) = (Args::default(), false, false);
    let mut pos = vec![];
    let mut it = argv.iter().map(|w| w.to_string_lossy().into_owned());
    while let Some(w) = it.next() {
        let mut val = |k: &str| it.next().ok_or(format!("material: {k} needs a value"));
        let num = |v: String, k: &str| {
            // num-lint: a command-line argument, never typed into the UI
            v.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(format!("material: {k} needs a number"))
        };
        match w.as_str() {
            "--json" => json = true,
            "--quiet" | "-q" => quiet = true,
            "--force" => a.force = true,
            "--out" | "-o" => a.out = Some(PathBuf::from(val("--out")?)),
            "--texture" => a.texture = Some(val("--texture")?),
            "--size" => a.size = Some(num(val("--size")?, "--size")?),
            "--rotation" => a.rotation = Some(num(val("--rotation")?, "--rotation")?),
            "--normal" => a.maps.push((SurfaceMap::Normal, val("--normal")?)),
            "--rough" => a.maps.push((SurfaceMap::Rough, val("--rough")?)),
            "--tone" => a.maps.push((SurfaceMap::Tone, val("--tone")?)),
            "--tone-size" => a.tone_size = Some(num(val("--tone-size")?, "--tone-size")?),
            f if f.starts_with("--") => return Err(format!("material: unknown option {f}")),
            _ => pos.push(w),
        }
    }
    let mut pos = pos.into_iter();
    a.file = PathBuf::from(pos.next().ok_or("material: missing file")?);
    a.name = pos.next();
    if pos.next().is_some() {
        return Err("material: too many arguments".into());
    }
    if a.changes() && (a.name.is_none() || a.out.is_none()) {
        return Err("material: a change needs a material name and --out <out.ddc>".into());
    }
    if !a.changes() && a.out.is_some() {
        return Err("material: nothing to change".into());
    }
    Ok((a, json, quiet))
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

fn set_texture(m: &mut Model, name: &str, a: &Args) -> Result<(), String> {
    let cur = m.material_textures().map_err(|e| e.to_string())?.into_iter().find(|r| r.material == name);
    let (scale, rot) = cur.as_ref().map_or((1.0, 0.0), |r| (r.tex.scale_m, r.tex.rotation_deg));
    let (scale_m, rotation_deg) = (a.size.unwrap_or(scale), a.rotation.unwrap_or(rot));
    let Some(t) = a.texture.as_deref() else {
        if a.size.is_none() && a.rotation.is_none() {
            return Ok(());
        }
        return m.set_material_texture_numbers(name, scale_m, rotation_deg).map_err(|e| e.to_string());
    };
    if t == "none" {
        return m.set_material_texture(name, None).map_err(|e| e.to_string());
    }
    let (source, image) = match t.split_once(':') {
        Some(("builtin", k)) => (TextureSource::Builtin(k.to_string()), None),
        Some(("file", p)) => {
            read(p)?;
            (TextureSource::File(p.to_string()), None)
        }
        Some(("embed", p)) => (TextureSource::Embedded, Some(read(p)?)),
        _ => return Err(format!("material: --texture {t}: expected builtin:KEY, file:PATH, embed:PATH or none")),
    };
    m.set_material_texture(name, Some((MaterialTexture { source, scale_m, rotation_deg }, image))).map_err(|e| e.to_string())
}

fn apply(m: &mut Model, name: &str, a: &Args) -> Result<(), String> {
    set_texture(m, name, a)?;
    for (map, path) in &a.maps {
        let image = (path != "none").then(|| read(path)).transpose()?;
        m.set_material_map(name, *map, image).map_err(|e| e.to_string())?;
    }
    if let Some(s) = a.tone_size {
        m.set_material_tone_scale(name, s).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// One line per material with a texture, or of the one asked for.
fn list(m: &Model, only: Option<&str>) -> Result<String, String> {
    let mut out = vec![];
    for r in m.material_textures().map_err(|e| e.to_string())? {
        if only.is_some_and(|n| n != r.material) {
            continue;
        }
        let source = match &r.tex.source {
            TextureSource::Builtin(k) => format!("builtin:{k}"),
            TextureSource::File(p) => format!("file:{p}"),
            TextureSource::Embedded => "embedded".into(),
        };
        let mut line = format!("{}: {source}, size {} m, rotation {}", r.material, r.tex.scale_m, r.tex.rotation_deg);
        for (map, key) in SurfaceMap::ALL.into_iter().zip(["normal", "rough", "tone"]) {
            if m.material_map(&r.material, map).map_err(|e| e.to_string())?.is_some() {
                line += &format!(", {key}");
                if map == SurfaceMap::Tone {
                    line += &format!(" every {} m", m.material_tone_scale(&r.material).map_err(|e| e.to_string())?);
                }
            }
        }
        out.push(line);
    }
    if out.is_empty() {
        out.push("no material pictures".into());
    }
    Ok(out.join("\n"))
}

fn work(a: &Args) -> Result<(Option<String>, Vec<String>, String), String> {
    if let Some(out) = a.out.as_ref().filter(|o| o.exists() && !a.force) {
        return Err(format!("{} exists; choose a new name or add --force", out.display()));
    }
    let mut loaded = crate::load::load(&a.file)?;
    let Some(out) = &a.out else {
        return Ok((None, vec![], list(&loaded.model, a.name.as_deref())?));
    };
    let name = a.name.as_deref().unwrap_or_default();
    let work = ddc_model::tool_steps::ToolWork::begin(&loaded.model).map_err(|e| e.to_string())?;
    apply(&mut loaded.model, name, a)?;
    work.end(&loaded.model, false).map_err(|e| e.to_string())?;
    let text = list(&loaded.model, Some(name))?;
    let warnings = crate::run::save(&mut loaded.model, out, a.force)?;
    Ok((Some(out.to_string_lossy().into_owned()), warnings, text))
}

pub fn run(a: &Args, json_out: bool, quiet: bool) -> (String, i32) {
    let t = Instant::now();
    progress(quiet, &format!("reading {}", a.file.display()));
    let (summary, step) = match guarded(|| work(a)) {
        Ok((out, w, text)) => (text, Step::pass("material", t, out, w)),
        Err(e) => (String::new(), Step::fail("material", t, e)),
    };
    let code = if step.ok { EXIT_OK } else { EXIT_FAILED };
    if json_out {
        let j = json!({
            "schema": LOG_SCHEMA, "command": "material", "exit": code,
            "summary": summary, "steps": [step.to_json()],
        });
        return (j.to_string(), code);
    }
    match &step.error {
        Some(e) => (crate::error_line("material", e), code),
        None => (format!("{summary}\n"), code),
    }
}
