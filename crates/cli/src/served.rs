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

pub(crate) const PICTURES: [&str; 3] = ["view_snapshot", "render_plan", "render_3d"];
pub(crate) const EXPORTS: [&str; 5] = ["export_ifc", "export_pdf", "export_xlsx", "export_energy", "export_dwg"];
const SAVES: [&str; 2] = ["request_apply", "save_project"];

/// Length and time of a file, to tell the one this run wrote from somebody else's.
pub(crate) type Stamp = Option<(u64, Option<web_time::SystemTime>)>;

pub(crate) fn stamp(p: &Path) -> Stamp {
    std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()))
}

/// What this run last wrote to `--out`.
#[derive(Default)]
pub(crate) struct Saved {
    pub stamp: Stamp,
    /// No change was made since.
    pub current: bool,
}

pub(crate) struct Files<'a> {
    /// The project the server was started on; never written.
    pub input: Option<&'a Path>,
    pub out: Option<&'a Path>,
    pub force: bool,
    pub saved: &'a mut Saved,
}

impl Files<'_> {
    /// `out` may be written: nothing is there, or what is there is what this run wrote.
    pub(crate) fn may_write(&self, out: &Path) -> bool {
        self.force || !out.exists() || (self.saved.stamp.is_some() && stamp(out) == self.saved.stamp)
    }

    /// The project with the queued work into `out`; with everything undone again, the project
    /// as it was, so that `out` never keeps discarded work. Above the limit for deletions, saving
    /// waits for a person.
    pub(crate) fn write(&mut self, live: &LiveProject, out: &Path) -> Result<(), String> {
        match self.input {
            Some(i) if live.queued() == 0 => {
                let part = out.with_extension(format!("part-{}", std::process::id()));
                let done = std::fs::copy(i, &part).and_then(|_| std::fs::rename(&part, out));
                if let Err(e) = done {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{}: {e}", out.display()));
                }
            }
            _ => live.save_unconfirmed(out)?,
        }
        *self.saved = Saved { stamp: stamp(out), current: true };
        Ok(())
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

/// A JSON object as a reply of the tools: its fields beside the fence, not one escaped string.
pub(crate) fn data(v: Value) -> ToolOutcome {
    ToolOutcome::ok(format!("{},{}", ddc_ai::mcp::tools::FENCE, &v.to_string()[1..]))
}

/// `Some`: the tool cannot work with no editor window, and what to do instead.
pub(crate) fn needs_window(name: &str) -> Option<String> {
    if !ddc_ai::mcp::tools::NEEDS_WINDOW.contains(&name) {
        return None;
    }
    Some(format!(
        "{name} needs the editor window. Without it writes are queued (a server on stdio saves them by itself, one on HTTP only when started with --out); take one back with drop_item and its item number"
    ))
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
        let state = match (files.saved.current, live.queued()) {
            (true, _) => "applied",
            (false, 0) => "none",
            _ => "open",
        };
        Ok(data(json!({"queued": live.queued(), "last": {"state": state}})))
    } else {
        return None;
    };
    Some(done.unwrap_or_else(|e| ToolOutcome::error(format!("{name}: {e}"))))
}

fn save(live: &LiveProject, files: &mut Files<'_>) -> Result<ToolOutcome, String> {
    let out = files.out.ok_or("start the server with --out <new.ddc> to save")?;
    if live.queued() == 0 && files.saved.stamp.is_none() {
        return Err("nothing to save yet: no change was made".into());
    }
    if !files.may_write(out) {
        return Err(format!("{} is somebody else's file and is kept; restart with another --out", out.display()));
    }
    files.write(live, out)?;
    let v = json!({"state": "applied", "saved_to": out.display().to_string(), "note": "written at once: this server has no window and no confirm card"});
    Ok(data(v))
}

/// A plain name in the `exports` folder; a name that is taken gets a number. `exts` are the
/// extensions of the format, the first is added to a name without one.
fn export_path(folder: &Path, stem: &str, exts: &[&str], asked: Option<&str>) -> Result<PathBuf, String> {
    let ext = exts[0];
    let name = asked.map_or_else(|| format!("{stem}.{ext}"), str::to_string);
    let p = Path::new(&name);
    if name.contains(['/', '\\', ':']) || p.file_name().is_none_or(|f| f != p.as_os_str()) {
        return Err(format!("{name}: give a plain file name, no folders"));
    }
    let ext = p.extension().map_or_else(|| ext.to_string(), |e| e.to_string_lossy().into_owned());
    if !exts.iter().any(|x| ext.eq_ignore_ascii_case(x)) {
        let want: Vec<String> = exts.iter().map(|x| format!(".{x}")).collect();
        return Err(format!("{name}: the file must end in {}", want.join(" or ")));
    }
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
    let asked = args[if name == "export_dwg" { "path" } else { "file" }].as_str();
    let asked_ext = asked.and_then(|f| Path::new(f).extension()).map(|e| e.to_string_lossy().to_ascii_lowercase());
    let book = args["kind"].as_str().unwrap_or("workbook").trim().to_lowercase();
    let (fmt, exts): (_, &[&str]) = match name {
        "export_ifc" => ("ifc", &["ifc"]),
        "export_pdf" => ("pdf", &["pdf"]),
        "export_dwg" => ("dwg", &["dwg"]),
        "export_xlsx" if book == "workbook" || book == "model" => ("xlsx", &["xlsx"]),
        "export_xlsx" if book == "estimate" => ("estimate", &["xlsx"]),
        "export_xlsx" if book.starts_with("schedule:") => {
            return Err("one schedule as a file needs the editor window; kind workbook writes the tables of the whole model, and the tool schedule reads one".into())
        }
        "export_xlsx" => return Err(format!("kind {book}: use workbook or estimate")),
        _ if asked_ext.as_deref() == Some("idf") => ("idf", &["idf"]),
        _ => ("gbxml", &["gbxml", "xml", "idf"]),
    };
    let folder = files.folder()?;
    let stem = files
        .out
        .or(files.input)
        .and_then(Path::file_stem)
        .map_or_else(|| "project".into(), |s| s.to_string_lossy().into_owned());
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let out = export_path(&folder, &stem, exts, asked)?;
    let snap = snapshot(live, files.input)?;
    let mut loaded = load::load(&snap.path)?;
    let fmt = Format::parse(fmt)?;
    if export::is_sheet_format(fmt) {
        export::add_auto_sheets(&mut loaded.model)?;
    }
    let numbers: Vec<&str> = args["sheets"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !numbers.is_empty() {
        export::only_sheets(&loaded.model, &numbers)?;
    }
    let _links = ddc_app::schedule::linked::home_of(files.input);
    let warnings = export::write_from(&loaded.model, fmt, &out, Some(&snap.path), false);
    export::reset_view();
    // the command line's advice means nothing to a client
    let warnings = warnings.map_err(|e| if e.contains("--auto-sheets") { "the model has no level or sheet to print".to_string() } else { e })?;
    let mut said = json!({"written": out.display().to_string(), "warnings": warnings});
    if let Some(line) = ddc_ai::star::take() {
        said[ddc_ai::star::NOTE_KEY] = json!(line);
    }
    Ok(data(said))
}

/// Compass names and camera presets as the yaw and pitch `ddc render` takes.
fn camera(args: &Value) -> (f32, f32) {
    // the renderer's yaw is counter-clockwise from +X, a compass bearing clockwise from north
    let from_bearing = |b: f32| 90.0 - b;
    let c = if args["camera"].is_object() { &args["camera"] } else { &args["pose"] };
    let (mut yaw, mut pitch) = match c["preset"].as_str() {
        Some("top") => (-90.0, 89.0),
        Some("front") => (-90.0, 0.0),
        Some("back") => (90.0, 0.0),
        Some("left") => (180.0, 0.0),
        Some("right") => (0.0, 0.0),
        _ => (-126.0, 34.0),
    };
    let names = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    if let Some(i) = c["compass"].as_str().and_then(|w| names.iter().position(|n| n.eq_ignore_ascii_case(w))) {
        yaw = from_bearing(i as f32 * 45.0);
    }
    if c["top"].as_bool() == Some(true) {
        (yaw, pitch) = (-90.0, 89.0);
    }
    if let Some(b) = c["iso"].as_f64() {
        (yaw, pitch) = (from_bearing(b as f32), 35.0);
    }
    yaw = c["yaw"].as_f64().map_or(yaw, |v| v as f32);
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
    use ddc_app::ai::render_req::{Picture, MAX_PIXELS, MAX_SIDE};
    let asked = args["picture"].as_str().filter(|_| plan.is_none()).map(|s| Picture::parse(s, MAX_SIDE, MAX_PIXELS)).transpose()?;
    let frame = match asked {
        Some(p) => (Some(p.w), Some(p.h), Some(p.clear)),
        None => (args["max_px"].as_u64().map(|v| v as u32), None, None),
    };
    let what = match &plan {
        Some(l) => format!("plan of {l}"),
        None => format!("3D from yaw {yaw} deg, pitch {pitch} deg"),
    };
    let (png, width, height) = crate::render::png(&snap.path, plan, yaw, pitch, frame)?;
    let ignored: Vec<&str> = ["region", "scale", "underlay", "target", "highlight", "labels"]
        .into_iter()
        .filter(|k| !args[*k].is_null())
        .chain(["rect", "cut", "eye_h"].into_iter().filter(|k| !pose[*k].is_null()))
        .collect();
    let mut v = json!({"view": what, "width": width, "height": height});
    if !ignored.is_empty() {
        v["ignored"] = json!({"fields": ignored, "why": "the whole view is drawn without the editor window"});
    }
    let mut o = data(v);
    o.images = vec![ImageData { mime: "image/png", bytes: Arc::new(png), width, height }];
    Ok(o)
}

/// The same findings said again after the next call cost the client tokens and tell nothing new.
pub(crate) fn once(last: &mut String, reply: &mut String) {
    let Ok(mut v) = serde_json::from_str::<Value>(reply) else { return };
    let Some(note) = v["critic"].as_str() else { return };
    // the first line counts the cycles
    let findings = note.split_once('\n').map_or(note, |x| x.1).to_string();
    if *last == findings {
        v["critic"] = json!("critic: the same findings as in the reply before");
        *reply = v.to_string();
    } else {
        *last = findings;
    }
}

/// An argument error said to a client that has no command line.
pub(crate) fn for_client(name: &str, error: &str) -> String {
    let said = error.replace(&format!("ddc tool show {name}"), &format!("describe_tool {{\"name\":\"{name}\"}} shows the arguments"));
    // a file such as house.ddc in the reason is no command
    let command = |(i, _): (usize, &str)| !said[..i].ends_with(|c: char| c.is_alphanumeric() || ".-_".contains(c));
    if said.match_indices("ddc ").any(command) {
        return format!("{name}: not available on a server without the editor window; find_tools searches the tools that are");
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finding_is_said_in_full_once() {
        let mut last = String::new();
        for (cycle, short) in [(1, false), (2, true)] {
            let mut r = json!({"ok": 1, "critic": format!("critic cycle {cycle}/3: fix\n- [check] x")}).to_string();
            once(&mut last, &mut r);
            assert_eq!(r.contains("same findings"), short, "{r}");
        }
    }

    #[test]
    fn the_eye_stands_on_the_side_asked_for() {
        for (args, yaw) in [(json!({"pose": {"compass": "N"}}), 90.0), (json!({"pose": {"compass": "E"}}), 0.0), (json!({"camera": {"preset": "front"}}), -90.0), (json!({}), -126.0)] {
            assert_eq!(camera(&args).0, yaw, "{args}");
        }
    }

    #[test]
    fn exports_use_the_file_extension_of_their_format() {
        let d = std::env::temp_dir().join(format!("ddc_served_ext_{}", std::process::id()));
        let energy: &[&str] = &["gbxml", "xml", "idf"];
        for exts in [&["ifc"][..], &["pdf"], &["xlsx"], &["idf"], energy] {
            for ext in exts {
                for name in [format!("m.{ext}"), format!("m.{}", ext.to_uppercase()), format!("m.old.{ext}")] {
                    assert_eq!(export_path(&d, "a", exts, Some(&name)).unwrap(), d.join(&name), "{name}");
                }
                for name in [format!("m.{ext}.txt"), format!("m.{ext}."), format!("m.{ext} "), "m.txt".into(), "m.".into()] {
                    let e = export_path(&d, "a", exts, Some(&name)).unwrap_err();
                    assert!(e.contains(&format!("must end in .{}", exts[0])), "{name}: {e}");
                }
            }
            assert_eq!(export_path(&d, "a", exts, Some("m")).unwrap(), d.join(format!("m.{}", exts[0])));
        }
    }

    #[test]
    fn exports_take_plain_names_and_never_an_existing_file() {
        let d = std::env::temp_dir().join(format!("ddc_served_names_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.ifc"), b"x").unwrap();
        assert_eq!(export_path(&d, "a", &["ifc"], None).unwrap(), d.join("a-2.ifc"));
        assert_eq!(export_path(&d, "a", &["ifc"], Some("b.ifc")).unwrap(), d.join("b.ifc"));
        for bad in ["../x.ifc", "c:x.ifc", "d/x.ifc", ".."] {
            assert!(export_path(&d, "a", &["ifc"], Some(bad)).is_err(), "{bad}");
        }
        assert!(for_client("x", "x: bad (ddc tool show x)").contains("describe_tool"));
        assert!(!for_client("x", "x: run ddc open in.ddc").contains("ddc "));
        assert!(!for_client("x", "x: `ddc open in.ddc` writes it").contains("ddc "));
        let reason = "x: C:/work/house.ddc is not a project file";
        assert_eq!(for_client("x", reason), reason, "a file name is no command");
        let _ = std::fs::remove_dir_all(&d);
    }
}
