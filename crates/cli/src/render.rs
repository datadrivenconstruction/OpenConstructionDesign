// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc render <project.ddc>`: a picture of a project without a window or a GPU, so that whoever
//! builds a model on the command line can look at it after every stage. 3D is drawn on the CPU
//! from the model's own scene; a plan is the level's sheet, rasterized.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

use ddc_app::ai_photo::{picture_with, Frame, Stage};
use serde_json::json;

use crate::cmd::{run_job, Job};
use crate::export::{Format, PICTURE_WIDTH, VIEW_LEVEL};
use crate::{EXIT_FAILED, EXIT_OK, LOG_SCHEMA};

pub const USAGE: &str = "ddc render <project.ddc> [--plan <level>] [--yaw <deg>] [--pitch <deg>] [--size <px>|<w>x<h>] [--bg white|transparent] [--out <file.png>]

Writes a PNG of the project without a window or a GPU, so you can look at what you built after
every stage. 3D (default): the whole model from a compass angle (--yaw, default 35) and an
elevation (--pitch, default 30), each category in its own colour, with a legend of the colours
in the answer. --plan <level>: the plan of that level on its sheet (name as `ddc info` lists
it), drawn as the print sheet is: tags, dimensions and the title block are text, shaped as in the
PDF (also right to left). --size is the width in pixels
(16 to 2048 for 3D, 256 to 4096 for a plan; default 1024 for 3D and 1600 for a plan); 3D takes
the height too, as in 1600x900, and --bg, the ground behind the model. --out defaults to <project>-3d.png or
<project>-plan.png beside the project; an existing PNG is replaced, any other file is kept.
3D work of more than 2 seconds is told on stderr with the floor it is at; --quiet switches that off.
The project is never changed. Exit 0 written, 2 nothing written.
";

#[derive(Clone, Debug, PartialEq)]
pub struct Args {
    pub project: PathBuf,
    pub plan: Option<String>,
    pub yaw: f32,
    pub pitch: f32,
    pub size: Option<u32>,
    pub height: Option<u32>,
    /// `--bg`: `true` transparent, `false` white.
    pub clear: Option<bool>,
    pub out: Option<PathBuf>,
}

/// `rest` is what follows `render`; gives the arguments, `--json` and `--quiet`.
pub fn parse(rest: &[OsString]) -> Result<(Args, bool, bool), String> {
    let mut a = Args { project: PathBuf::new(), plan: None, yaw: 35.0, pitch: 30.0, size: None, height: None, clear: None, out: None };
    let (mut json, mut quiet) = (false, false);
    let mut words: Vec<String> = vec![];
    let mut it = rest.iter().map(|s| s.to_string_lossy().into_owned());
    while let Some(w) = it.next() {
        let mut val = |n: &str| it.next().ok_or(format!("render: {n} needs a value"));
        let num = |s: String, n: &str| ddc_model::parse_invariant(&s).map(|v| v as f32).ok_or_else(|| format!("render: {n} {s}: expected a number"));
        match w.as_str() {
            "--json" => json = true,
            "--quiet" | "-q" => quiet = true,
            "--plan" => a.plan = Some(val("--plan")?),
            "--yaw" => a.yaw = num(val("--yaw")?, "--yaw")?,
            "--pitch" => a.pitch = num(val("--pitch")?, "--pitch")?,
            "--size" => {
                let v = val("--size")?;
                let px = |s: &str| s.parse::<u32>().map_err(|_| format!("render: --size {v}: expected a number of pixels"));
                match v.split_once('x') {
                    Some((w, h)) => (a.size, a.height) = (Some(px(w)?), Some(px(h)?)),
                    None => (a.size, a.height) = (Some(px(&v)?), None),
                }
            }
            "--bg" => {
                a.clear = Some(match val("--bg")?.as_str() {
                    "white" => false,
                    "transparent" => true,
                    v => return Err(format!("render: --bg {v}: expected white or transparent")),
                });
            }
            "--out" | "-o" => a.out = Some(PathBuf::from(val("--out")?)),
            f if f.starts_with("--") => return Err(format!("render: unknown option {f} (ddc render --help)")),
            _ => words.push(w),
        }
    }
    match words.as_slice() {
        [p] => a.project = PathBuf::from(p),
        [] => return Err("render: missing the project file (ddc render --help)".into()),
        _ => return Err("render: too many arguments; quote a level name with spaces".into()),
    }
    if a.plan.as_deref().is_some_and(|l| l.trim().is_empty()) {
        return Err("render: --plan needs a level name".into());
    }
    if a.plan.is_some() && (a.height.is_some() || a.clear.is_some()) {
        return Err("render: a height and --bg are for 3D; a plan has the shape of its sheet".into());
    }
    let frame = Frame { w: a.size.unwrap_or(1024), h: a.height, clear: a.clear };
    match a.size {
        Some(px) if a.plan.is_some() && !(256..=4096).contains(&px) => {
            return Err(format!("render: --size {px}: a plan can have 256 to 4096 pixels across"));
        }
        _ if a.plan.is_none() => {
            frame.size().map_err(|e| format!("render: --size: {e}"))?;
        }
        _ => {}
    }
    Ok((a, json, quiet))
}

fn default_out(a: &Args) -> PathBuf {
    let stem = a.project.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let kind = if a.plan.is_some() { "plan" } else { "3d" };
    a.project.with_file_name(format!("{stem}-{kind}.png"))
}

/// A file that is not a PNG is somebody's data: it is never replaced.
fn writable(out: &Path, project: &Path) -> Result<(), String> {
    crate::export::check_out(out, &[project])?;
    let Ok(head) = std::fs::read(out).map(|b| b.into_iter().take(8).collect::<Vec<u8>>()) else {
        return Ok(());
    };
    if head.starts_with(&[0x89, b'P', b'N', b'G']) {
        Ok(())
    } else {
        Err(format!("{} exists and is not a PNG: choose another --out", out.display()))
    }
}

struct Made {
    png: Vec<u8>,
    w: u32,
    h: u32,
    legend: Vec<(String, String, f32)>,
    covered: Option<f32>,
    note: String,
}

fn plan(a: &Args, level: &str) -> Result<Made, String> {
    let tmp = std::env::temp_dir().join(format!("ddc_render_{}.svg", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    *VIEW_LEVEL.lock().map_err(|e| e.to_string())? = Some(level.trim().to_string());
    *PICTURE_WIDTH.lock().map_err(|e| e.to_string())? = Some(a.size.unwrap_or(1600).clamp(256, 4096));
    let job = Job { id: None, file: a.project.clone(), info: false, exports: vec![(Format::Svg, tmp.clone())], force: true, bad: None };
    let r = run_job(&job, &[a.project.as_path()], true);
    *PICTURE_WIDTH.lock().map_err(|e| e.to_string())? = None;
    if let Some(bad) = r.steps.iter().find(|s| !s.ok) {
        let _ = std::fs::remove_file(&tmp);
        return Err(bad.error.clone().unwrap_or_else(|| format!("{} failed", bad.name)));
    }
    let png = std::fs::read(&tmp).map_err(|e| format!("{}: {e}", tmp.display()));
    let _ = std::fs::remove_file(&tmp);
    let png = png?;
    let side = |at: usize| png.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    Ok(Made {
        w: side(16),
        h: side(20),
        png,
        legend: vec![],
        covered: None,
        note: "the sheet as drawn for print: room names, tags and dimensions are text on it; ddc tool query_elements lists ids".into(),
    })
}

/// A picture that takes longer says this often what it is doing.
pub(crate) const EVERY: Duration = Duration::from_secs(2);

/// A line on stderr; a caller that closed it does not lose the picture.
pub(crate) fn say_err(s: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{s}");
}

/// The picture of a project as PNG bytes with its size.
pub(crate) fn png(project: &Path, plan_of: Option<String>, yaw: f32, pitch: f32, frame: (Option<u32>, Option<u32>, Option<bool>)) -> Result<(Vec<u8>, u32, u32), String> {
    let (size, height, clear) = frame;
    let a = Args { project: project.to_path_buf(), plan: plan_of, yaw, pitch, size, height, clear, out: None };
    let made = crate::guarded(|| match &a.plan {
        Some(level) => plan(&a, level),
        None => solid(&a, true),
    });
    crate::export::reset_view();
    let made = made?;
    Ok((made.png, made.w, made.h))
}

/// Runs `f`; every `every` while it runs, `print` gets the stage `f` told last.
pub(crate) fn telling<R>(every: Duration, print: &(dyn Fn(&str) + Sync), f: impl FnOnce(&mut dyn FnMut(Stage)) -> R) -> R {
    let now = Mutex::new(String::from("reading the project"));
    let (tx, rx) = channel::<()>();
    std::thread::scope(|s| {
        // the sender ends with this closure, also when `f` panics: the thread stops then
        let _tx = tx;
        let now = &now;
        s.spawn(move || {
            while rx.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {
                let text = now.lock().map(|t| t.clone()).unwrap_or_default();
                print(&text);
            }
        });
        f(&mut |stage| {
            if let Ok(mut t) = now.lock() {
                *t = match stage {
                    Stage::Floor(i, n, name) => format!("building floor {i} of {n} ({name})"),
                    Stage::Rest => "building terrain, pipes, components and masses".into(),
                    Stage::Draw => "drawing the picture".into(),
                };
            }
        })
    })
}

fn solid(a: &Args, quiet: bool) -> Result<Made, String> {
    let print = |s: &str| {
        if !quiet {
            say_err(&format!("render: {s}"));
        }
    };
    let frame = Frame { w: a.size.unwrap_or(1024), h: a.height, clear: a.clear };
    let p = telling(EVERY, &print, |say| picture_with(&a.project, a.yaw, a.pitch, frame, say))?;
    let legend = p.legend.iter().map(|(n, c, s)| (n.to_string(), format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]), *s)).collect();
    Ok(Made { png: p.png, w: p.w, h: p.h, legend, covered: Some(p.covered), note: p.left_out })
}

fn work(a: &Args, quiet: bool) -> Result<(PathBuf, Made), String> {
    if !a.project.is_file() {
        return Err(format!("no project file {}", a.project.display()));
    }
    let out = a.out.clone().unwrap_or_else(|| default_out(a));
    writable(&out, &a.project)?;
    let made = match &a.plan {
        Some(level) => plan(a, level)?,
        None => solid(a, quiet)?,
    };
    ddc_io::fsutil::replace_durably_bytes(&out, &made.png).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok((out, made))
}

/// The pictures to judge a model by: 3D from two opposite corners and the plan of every level,
/// written into `dir`. Returns the files made and what could not be drawn.
pub fn all_views(project: &Path, dir: &Path) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let levels: Vec<String> = crate::guarded(|| {
        let l = crate::load::load(project)?;
        Ok(l.model.level_list().map_err(|e| e.to_string())?.into_iter().map(|l| l.1).collect())
    })?;
    let view = |plan: Option<String>, yaw: f32, name: String| Args {
        project: project.to_path_buf(),
        plan,
        yaw,
        pitch: 30.0,
        size: None,
        height: None,
        clear: None,
        out: Some(dir.join(name)),
    };
    let mut wanted = vec![view(None, 35.0, "3d-front.png".into()), view(None, 215.0, "3d-back.png".into())];
    wanted.extend(levels.into_iter().enumerate().map(|(i, l)| view(Some(l), 35.0, format!("plan-{}.png", i + 1))));
    let (mut made, mut failed) = (vec![], vec![]);
    for a in wanted {
        match crate::guarded(|| work(&a, true)) {
            Ok((out, _)) => made.push(out),
            Err(e) => failed.push(match &a.plan {
                Some(l) => format!("plan of {l}: {e}"),
                None => format!("3D: {e}"),
            }),
        }
    }
    *VIEW_LEVEL.lock().map_err(|e| e.to_string())? = None;
    Ok((made, failed))
}

/// Where the pictures of `name` go when no folder is given: never the result folder.
pub fn look_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ddc_look_{}_{name}", std::process::id()))
}

/// Returns (stdout text, exit code).
pub fn run(a: &Args, json_out: bool, quiet: bool) -> (String, i32) {
    match crate::guarded(|| work(a, quiet)) {
        Ok((out, m)) => {
            let what = match &a.plan {
                Some(l) => format!("plan of {l}"),
                None => format!("3D from yaw {} deg, pitch {} deg", a.yaw, a.pitch),
            };
            let next = format!("look at {} now; then ddc tool run_checks --project {}; correct what you see before the next stage", out.display(), a.project.display());
            if json_out {
                let legend: Vec<_> = m.legend.iter().map(|(n, c, s)| json!({"category": n, "color": c, "share": s})).collect();
                let v = json!({"schema": LOG_SCHEMA, "command": "render", "exit": EXIT_OK, "image": out.to_string_lossy(),
                    "width": m.w, "height": m.h, "view": what, "legend": legend, "covered": m.covered, "note": m.note, "next": next});
                return (v.to_string(), EXIT_OK);
            }
            let mut s = format!("picture: {} ({}x{}, {what})\n", out.display(), m.w, m.h);
            if !m.legend.is_empty() {
                let l: Vec<String> = m.legend.iter().map(|(n, c, sh)| format!("{n} {c} {:.0} %", sh * 100.0)).collect();
                s += &format!("colours: {}\n", l.join(", "));
            }
            if let Some(c) = m.covered {
                s += &format!("the model covers {:.0} % of the picture\n", c * 100.0);
            }
            if !m.note.is_empty() {
                s += &format!("note: {}\n", m.note);
            }
            s += &format!("next: {next}\n");
            (s, EXIT_OK)
        }
        Err(e) => {
            if json_out {
                return (json!({"schema": LOG_SCHEMA, "command": "render", "exit": EXIT_FAILED, "error": e}).to_string(), EXIT_FAILED);
            }
            (crate::error_line("render", &e), EXIT_FAILED)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<OsString> {
        s.split_whitespace().map(OsString::from).collect()
    }

    #[test]
    fn long_work_tells_its_floor_and_short_work_nothing() {
        let said = Mutex::new(vec![]);
        let print = |s: &str| said.lock().unwrap().push(s.to_string());
        assert_eq!(telling(Duration::from_secs(60), &print, |say| { say(Stage::Draw); 7 }), 7);
        assert!(said.lock().unwrap().is_empty());
        telling(Duration::from_millis(1), &print, |say| {
            say(Stage::Floor(12, 60, "L12"));
            while !said.lock().unwrap().iter().any(|s| s == "building floor 12 of 60 (L12)") {
                std::thread::yield_now();
            }
        });
    }

    #[test]
    fn render_arguments_parse_and_refuse_what_they_must() {
        let (a, json, _) = parse(&words("house.ddc --plan Level --yaw 10.5 --size 800 --json")).unwrap();
        assert_eq!((a.plan.as_deref(), a.yaw, a.size, json), (Some("Level"), 10.5, Some(800), true));
        assert_eq!(default_out(&a), PathBuf::from("house-plan.png"));
        let (b, _, _) = parse(&words("house.ddc")).unwrap();
        assert_eq!(default_out(&b), PathBuf::from("house-3d.png"));
        assert!(parse(&words("")).unwrap_err().contains("missing the project"));
        assert!(parse(&words("a.ddc b.ddc")).unwrap_err().contains("too many"));
        assert!(parse(&words("a.ddc --bogus")).unwrap_err().contains("unknown option"));
        let (c, _, _) = parse(&words("a.ddc --size 1600x900 --bg transparent")).unwrap();
        assert_eq!((c.size, c.height, c.clear), (Some(1600), Some(900), Some(true)));
        assert!(parse(&words("a.ddc --size 1600x")).unwrap_err().contains("expected a number"));
        assert_eq!(parse(&words("a.ddc --size 100x100")).unwrap().0.size, Some(100));
        assert!(parse(&words("a.ddc --size 5000x5000")).unwrap_err().contains("16 to 2048"));
        assert!(parse(&words("a.ddc --plan L1 --size 5000")).unwrap_err().contains("256 to 4096"));
        assert!(parse(&words("a.ddc --plan L1 --size 4000")).is_ok());
        assert!(parse(&words("a.ddc --bg blue")).unwrap_err().contains("white or transparent"));
        assert!(parse(&words("a.ddc --plan L1 --bg white")).unwrap_err().contains("for 3D"));
        assert!(parse(&words("a.ddc --yaw north")).unwrap_err().contains("expected a number"));
    }
}
