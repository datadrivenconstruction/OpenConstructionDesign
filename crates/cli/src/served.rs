// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a headless MCP server does itself because the editor window does it otherwise: pictures
//! of the model, exports into the project's `exports` folder and saving while it runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_ai::{ImageData, ToolOutcome};
use ddc_app::ai::headless::LiveProject;
use serde_json::{json, Value};

use crate::export::{self, Format};
use crate::load;

const PICTURES: [&str; 3] = ["view_snapshot", "render_plan", "render_3d"];
const EXPORTS: [&str; 4] = ["export_ifc", "export_pdf", "export_xlsx", "export_energy"];
const SAVES: [&str; 2] = ["request_apply", "save_project"];

/// Length and time of a file, to tell the one this run wrote from somebody else's.
pub(crate) type Stamp = Option<(u64, Option<std::time::SystemTime>)>;

pub(crate) fn stamp(p: &Path) -> Stamp {
    std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()))
}

pub(crate) struct Files<'a> {
    /// The project the server was started on; never written.
    pub input: Option<&'a Path>,
    pub out: Option<&'a Path>,
    pub force: bool,
    /// What `out` was when this run last wrote it.
    pub mine: &'a mut Stamp,
}

impl Files<'_> {
    /// `out` may be written: nothing is there, or what is there is what this run wrote.
    pub(crate) fn may_write(&self, out: &Path) -> bool {
        self.force || !out.exists() || (self.mine.is_some() && stamp(out) == *self.mine)
    }

    fn folder(&self) -> Result<PathBuf, String> {
        let near = self.out.or(self.input).ok_or("start the server with --out <new.ddc>: exports go beside it")?;
        let dir = near.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Ok(dir.join("exports"))
    }
}

/// The project with the queued work, in a file that is removed when this goes.
struct Snapshot {
    path: PathBuf,
    made: bool,
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        if self.made {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn snapshot(live: &LiveProject, input: Option<&Path>) -> Result<Snapshot, String> {
    if let Some(p) = input.filter(|_| live.queued() == 0) {
        return Ok(Snapshot { path: p.to_path_buf(), made: false });
    }
    let path = std::env::temp_dir().join(format!("ddc_served_{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&path);
    live.save_copy(&path)?;
    Ok(Snapshot { path, made: true })
}

/// `None`: not one of these tools.
pub(crate) fn answer(live: &LiveProject, name: &str, args: &Value, files: &mut Files<'_>) -> Option<ToolOutcome> {
    let done = if PICTURES.contains(&name) {
        picture(live, name, args, files)
    } else if EXPORTS.contains(&name) {
        write_export(live, name, args, files)
    } else if SAVES.contains(&name) {
        save(live, files)
    } else if name == "draft_status" {
        let state = if live.queued() == 0 { "none" } else { "open" };
        Ok(ToolOutcome::ok(json!({"queued": live.queued(), "last": {"state": state}}).to_string()))
    } else {
        return None;
    };
    Some(done.unwrap_or_else(|e| ToolOutcome::error(format!("{name}: {e}"))))
}

fn save(live: &LiveProject, files: &mut Files<'_>) -> Result<ToolOutcome, String> {
    let out = files.out.ok_or("start the server with --out <new.ddc> to save")?;
    if live.queued() == 0 {
        return Err("nothing to save yet: no change was made".into());
    }
    if !files.may_write(out) {
        return Err(format!("{} is somebody else's file and is kept; restart with another --out", out.display()));
    }
    live.save_copy(out)?;
    *files.mine = stamp(out);
    Ok(ToolOutcome::ok(json!({"state": "applied", "saved_to": out.display().to_string()}).to_string()))
}

/// A plain name in the `exports` folder; a name that is taken gets a number.
fn export_path(folder: &Path, stem: &str, ext: &str, asked: Option<&str>) -> Result<PathBuf, String> {
    let name = asked.map_or_else(|| format!("{stem}.{ext}"), str::to_string);
    let p = Path::new(&name);
    if name.contains(['/', '\\', ':']) || p.file_name().is_none_or(|f| f != p.as_os_str()) {
        return Err(format!("{name}: give a plain file name, no folders"));
    }
    let ext = p.extension().map_or_else(|| ext.to_string(), |e| e.to_string_lossy().into_owned());
    let stem = p.file_stem().map_or_else(|| stem.to_string(), |s| s.to_string_lossy().into_owned());
    let mut out = folder.join(format!("{stem}.{ext}"));
    let mut n = 1;
    while out.exists() {
        n += 1;
        out = folder.join(format!("{stem}-{n}.{ext}"));
    }
    Ok(out)
}

fn write_export(live: &LiveProject, name: &str, args: &Value, files: &mut Files<'_>) -> Result<ToolOutcome, String> {
    ddc_ai::mcp::tools::validate(name, args)?;
    if !args["sheets"].is_null() {
        return Err("choosing sheets needs the editor window; without sheets every sheet is printed".into());
    }
    let asked = args["file"].as_str();
    let asked_ext = asked.and_then(|f| Path::new(f).extension()).map(|e| e.to_string_lossy().to_ascii_lowercase());
    let (fmt, ext) = match name {
        "export_ifc" => ("ifc", "ifc"),
        "export_pdf" => ("pdf", "pdf"),
        "export_xlsx" if args["kind"].as_str().is_none_or(|k| k == "model") => ("xlsx", "xlsx"),
        "export_xlsx" if args["kind"].as_str() == Some("estimate") => ("estimate", "xlsx"),
        "export_xlsx" => return Err("only the model workbook and the estimate are written without the editor".into()),
        _ if asked_ext.as_deref() == Some("idf") => ("idf", "idf"),
        _ => ("gbxml", "gbxml"),
    };
    let folder = files.folder()?;
    let stem = files
        .out
        .or(files.input)
        .and_then(Path::file_stem)
        .map_or_else(|| "project".into(), |s| s.to_string_lossy().into_owned());
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let out = export_path(&folder, &stem, ext, asked)?;
    let snap = snapshot(live, files.input)?;
    let mut loaded = load::load(&snap.path)?;
    let fmt = Format::parse(fmt)?;
    if export::is_sheet_format(fmt) {
        export::add_auto_sheets(&mut loaded.model)?;
    }
    let warnings = export::write_from(&loaded.model, fmt, &out, Some(&snap.path), false)?;
    Ok(ToolOutcome::ok(json!({"written": out.display().to_string(), "warnings": warnings}).to_string()))
}

/// Compass names and camera presets as the yaw and pitch `ddc render` takes.
fn camera(args: &Value) -> (f32, f32) {
    let c = if args["camera"].is_object() { &args["camera"] } else { &args["pose"] };
    let (mut yaw, mut pitch) = match c["preset"].as_str() {
        Some("top") => (0.0, 89.0),
        Some("front") => (0.0, 0.0),
        Some("back") => (180.0, 0.0),
        Some("left") => (270.0, 0.0),
        Some("right") => (90.0, 0.0),
        _ => (35.0, 30.0),
    };
    let names = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    if let Some(i) = c["compass"].as_str().and_then(|w| names.iter().position(|n| n.eq_ignore_ascii_case(w))) {
        yaw = i as f32 * 45.0;
    }
    if c["top"].as_bool() == Some(true) {
        pitch = 89.0;
    }
    yaw = c["yaw"].as_f64().or_else(|| c["iso"].as_f64()).map_or(yaw, |v| v as f32);
    pitch = c["pitch"].as_f64().map_or(pitch, |v| v as f32);
    (yaw, pitch)
}

fn picture(live: &LiveProject, name: &str, args: &Value, files: &mut Files<'_>) -> Result<ToolOutcome, String> {
    let pose = &args["pose"];
    if let Some(k) = ["section", "room", "exploded", "current"].iter().find(|k| !pose[**k].is_null()) {
        return Err(format!("pose.{k} needs the editor window; without it: plan, compass, iso or top"));
    }
    let snap = snapshot(live, files.input)?;
    let level = match name {
        "render_plan" => Some(args["level"].clone()),
        _ => Some(pose["plan"].clone()).filter(|p| !p.is_null()),
    };
    let plan = match level {
        None => None,
        Some(asked) => {
            let l = load::load(&snap.path)?;
            let levels = l.model.level_list().map_err(|e| e.to_string())?;
            let found = levels.iter().find(|l| asked.is_null() || asked.as_i64() == Some(l.0) || asked.as_str() == Some(l.1.as_str()));
            let names: Vec<&str> = levels.iter().map(|l| l.1.as_str()).collect();
            Some(found.ok_or_else(|| format!("no level {asked}; the model has {}", names.join(", ")))?.1.clone())
        }
    };
    let (yaw, pitch) = camera(args);
    let size = args["max_px"].as_u64().map(|v| v as u32);
    let what = match &plan {
        Some(l) => format!("plan of {l}"),
        None => format!("3D from yaw {yaw} deg, pitch {pitch} deg"),
    };
    let (png, width, height) = crate::render::png(&snap.path, plan, yaw, pitch, size)?;
    let mut o = ToolOutcome::ok(json!({"view": what, "width": width, "height": height}).to_string());
    o.images = vec![ImageData { mime: "image/png", bytes: Arc::new(png), width, height }];
    Ok(o)
}

/// An argument error said to a client that has no command line.
pub(crate) fn for_client(name: &str, error: &str) -> String {
    let said = error.replace(&format!("ddc tool show {name}"), &format!("describe_tool {{\"name\":\"{name}\"}} shows the arguments"));
    if said.contains("ddc ") {
        return format!("{name}: not available on a server without the editor window; find_tools searches the tools that are");
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_take_plain_names_and_never_an_existing_file() {
        let d = std::env::temp_dir().join(format!("ddc_served_names_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.ifc"), b"x").unwrap();
        assert_eq!(export_path(&d, "a", "ifc", None).unwrap(), d.join("a-2.ifc"));
        assert_eq!(export_path(&d, "a", "ifc", Some("b.ifc")).unwrap(), d.join("b.ifc"));
        for bad in ["../x.ifc", "c:x.ifc", "d/x.ifc", ".."] {
            assert!(export_path(&d, "a", "ifc", Some(bad)).is_err(), "{bad}");
        }
        assert!(for_client("x", "x: bad (ddc tool show x)").contains("describe_tool"));
        assert!(!for_client("x", "x: run ddc open in.ddc").contains("ddc "));
        let _ = std::fs::remove_dir_all(&d);
    }
}
