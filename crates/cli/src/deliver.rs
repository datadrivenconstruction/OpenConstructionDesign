// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc deliver`: the hand-over of finished work. One project file and the exports asked for are
//! made in a temporary folder and only then put into the result folder, so it holds nothing else.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::json;

use ddc_model::{LockError, ProjectLock, Verified};

use crate::export::{self, Format};
use crate::{guarded_in, load, EXIT_FAILED, EXIT_OK, EXIT_PARTIAL, LOG_SCHEMA};

pub const USAGE: &str = "ddc deliver <project> --to <folder> [--name <name>] [--export <fmt>]... [--open] [--force]

Hands the finished work over: <folder>/<name>.ddc and one file for each --export (pdf, ifc,
dwg, xlsx, estimate, cobie, step, gbxml, ...), nothing else. They are made in a temporary folder
beside <folder> and moved in at the end: when anything fails, <folder> stays as it was, also with
--force. The project is handed over without cloud permissions and the AI journal. A model without
sheets gets a plan sheet per level in the drawing exports. It then draws 3D and every plan into a
temporary folder and lists those pictures to look at.
--name defaults to the input's name. An existing file is kept unless
--force. --open then starts the editor (ddc-app beside this program, or DDC_APP) on the
project. The last line printed is the path of the project file: give it to the person.
Exit 0 delivered, 1 delivered but not opened, 2 nothing delivered.
";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args {
    pub input: PathBuf,
    pub to: PathBuf,
    pub name: Option<String>,
    pub exports: Vec<String>,
    pub open: bool,
    pub force: bool,
}

/// `rest` is what follows `deliver`; gives the arguments, `--json` and `--quiet`.
pub fn parse(rest: &[OsString]) -> Result<(Args, bool, bool), String> {
    let mut a = Args::default();
    let (mut json, mut quiet) = (false, false);
    let mut words: Vec<PathBuf> = vec![];
    let mut it = rest.iter();
    while let Some(w) = it.next() {
        let text = w.to_string_lossy();
        let mut val = |n: &str| it.next().ok_or(format!("deliver: {n} needs a value"));
        match text.as_ref() {
            "--json" => json = true,
            "--quiet" | "-q" => quiet = true,
            "--to" => a.to = val("--to")?.into(),
            "--name" => a.name = Some(val("--name")?.to_string_lossy().into_owned()),
            "--export" => a.exports.push(val("--export")?.to_string_lossy().into_owned()),
            "--open" => a.open = true,
            "--force" | "--overwrite" => a.force = true,
            f if f.starts_with("--") => return Err(format!("deliver: unknown option {f} (ddc deliver --help)")),
            _ => words.push(w.into()),
        }
    }
    match words.len() {
        1 => a.input = words.remove(0),
        _ => return Err("deliver: give one project file (ddc deliver --help)".into()),
    }
    if a.to.as_os_str().is_empty() {
        return Err("deliver: say where: --to <folder>".into());
    }
    if a.name.as_deref().is_some_and(|n| n.trim().is_empty() || n.contains(['/', '\\', ':'])) {
        return Err("deliver: --name is a file name without a folder".into());
    }
    Ok((a, json, quiet))
}

/// The file of one export and its format.
fn file_of(name: &str, text: &str) -> Result<(Format, String), String> {
    let base = text.split(':').next().unwrap_or_default().to_ascii_lowercase();
    if base == "ddc" {
        return Err("deliver: the project file is always delivered; --export names the other files".into());
    }
    let fmt = Format::parse(text).map_err(|e| format!("deliver: {e}"))?;
    let file = match base.as_str() {
        "ifc2x3" | "ifc4" | "ifc4x3" => format!("{name}.ifc"),
        "step242" => format!("{name}.step"),
        "estimate" | "cobie" => format!("{name}-{base}.xlsx"),
        "journal" => format!("{name}-journal.json"),
        "journal-csv" => format!("{name}-journal.csv"),
        _ => format!("{name}.{base}"),
    };
    Ok((fmt, file))
}

struct Delivered {
    /// The project file first.
    files: Vec<PathBuf>,
    warnings: Vec<String>,
}

/// A new folder beside `folder` (same drive, so the last step is a rename), else inside it.
fn stage_for(folder: &Path) -> Result<PathBuf, String> {
    // only a folder made here is ever removed
    for n in 0..20 {
        let name = format!(".ddc-deliver-{}-{n}", std::process::id());
        for d in folder.parent().map(|p| p.join(&name)).into_iter().chain([folder.join(&name)]) {
            if std::fs::create_dir(&d).is_ok() {
                return Ok(d);
            }
        }
    }
    Err(format!("{}: nothing can be written here; choose another --to", folder.display()))
}

/// Moves `names` from `stage` into `folder`, all of them or none.
fn swap(stage: &Path, folder: &Path, names: &[OsString]) -> Result<(), String> {
    let old = stage.join(".old");
    std::fs::create_dir_all(&old).map_err(|e| format!("{}: {e}", old.display()))?;
    let mut done: Vec<(&OsString, bool)> = vec![];
    let mut failed = None;
    for n in names {
        let out = folder.join(n);
        let had = out.exists();
        if had {
            if let Err(e) = std::fs::rename(&out, old.join(n)) {
                failed = Some(format!("{} is in use or cannot be replaced: {e}", out.display()));
                break;
            }
        }
        done.push((n, had));
        if let Err(e) = std::fs::rename(stage.join(n), &out) {
            failed = Some(format!("{}: {e}", out.display()));
            break;
        }
    }
    let Some(why) = failed else { return Ok(()) };
    // every file is tried, then what stayed behind is said
    let mut stuck = vec![];
    for (n, had) in done.into_iter().rev() {
        let out = folder.join(n);
        if !stage.join(n).exists() {
            let _ = std::fs::remove_file(&out);
        }
        if had && std::fs::rename(old.join(n), &out).is_err() {
            stuck.push(out.display().to_string());
        }
    }
    if stuck.is_empty() {
        return Err(why);
    }
    Err(format!("{why}; the previous {} is in {}", stuck.join(", "), old.display()))
}

fn deliver(a: &Args) -> Result<Delivered, String> {
    let name = match &a.name {
        Some(n) => n.clone(),
        None => a.input.file_stem().map_or_else(|| "project".into(), |s| s.to_string_lossy().into_owned()),
    };
    let project = format!("{name}.ddc");
    let mut wanted = vec![];
    for text in &a.exports {
        let (fmt, file) = file_of(&name, text)?;
        if wanted.iter().any(|(_, f)| *f == file) {
            return Err(format!("deliver: two exports would write {file}"));
        }
        wanted.push((fmt, file));
    }
    // the delivered copy gets a fresh sum: a file that fails its own must not get through
    if a.input.extension().is_some_and(|x| x.eq_ignore_ascii_case("ddc")) && a.input.is_file() {
        let bad = |why: String| {
            format!("deliver: {} fails its own check ({why}): see `ddc info \"{}\" --verify`", a.input.display(), a.input.display())
        };
        match ddc_model::verify_file(&a.input) {
            Ok(Verified::Mismatch { .. }) => return Err(bad("the content changed since it was saved".into())),
            Err(e) => return Err(bad(e.to_string())),
            Ok(_) => {}
        }
    }
    let mut loaded = guarded_in("deliver", || load::load(&a.input))?;
    std::fs::create_dir_all(&a.to).map_err(|e| format!("{}: {e}", a.to.display()))?;
    let folder = std::path::absolute(&a.to).map_err(|e| format!("{}: {e}", a.to.display()))?;
    let stage = stage_for(&folder)?;
    let done = fill(a, &project, &wanted, &mut loaded, &stage, &folder);
    // a previous file that could not be put back stays where the error says it is
    let kept = done.is_err() && std::fs::read_dir(stage.join(".old")).is_ok_and(|mut r| r.next().is_some());
    if !kept {
        let _ = std::fs::remove_dir_all(&stage);
    }
    done
}

fn fill(
    a: &Args,
    project: &str,
    wanted: &[(Format, String)],
    loaded: &mut load::Loaded,
    stage: &Path,
    folder: &Path,
) -> Result<Delivered, String> {
    loaded
        .model
        .save_shared_copy(&stage.join(project), false, &mut |_, _| Ok(()))
        .map_err(|e| format!("the project could not be saved: {e}"))?;
    let mut warnings = loaded.warnings.clone();
    // after the project is saved: the sheets made for the drawings stay out of it
    if wanted.iter().any(|(f, _)| export::is_sheet_format(*f)) {
        export::add_auto_sheets(&mut loaded.model)?;
    }
    for (fmt, file) in wanted {
        let out = stage.join(file);
        let w = guarded_in("deliver", || export::write_from(&loaded.model, *fmt, &out, Some(&a.input), false))?;
        warnings.extend(w.into_iter().map(|w| format!("{file}: {w}")));
    }
    // everything an export made (svg sheets, the obj's materials), the project first
    let mut names: Vec<OsString> = std::fs::read_dir(stage)
        .map_err(|e| format!("{}: {e}", stage.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name())
        .collect();
    names.sort_by_key(|n| (n.to_str() != Some(project), n.clone()));
    // held until the new files are in: the editor cannot open one half-way
    let mut claims = vec![];
    for n in &names {
        let out = folder.join(n);
        if export::same_file(&out, &a.input) {
            return Err(format!("deliver: {} is the input itself: choose another folder or --name", out.display()));
        }
        // --force replaces files only: a folder of that name is somebody's work
        if out.exists() && !out.is_file() {
            return Err(format!("deliver: {} is a folder: choose another --to or --name", out.display()));
        }
        export::check_new(&out, &[], a.force)?;
        if out.is_file() && out.extension().is_some_and(|x| x == "ddc") {
            claims.push(ProjectLock::acquire(&out).map_err(|e| match e {
                LockError::Busy => format!("deliver: {} is open in the editor: close it there or choose another --name", out.display()),
                LockError::Io(e) => format!("{}: {e}", out.display()),
            })?);
        }
    }
    swap(stage, folder, &names)?;
    Ok(Delivered { files: names.iter().map(|n| folder.join(n)).collect(), warnings })
}

/// Starts the editor on `file` and leaves it running.
fn open_in_editor(file: &Path) -> Result<(), String> {
    let app = match std::env::var_os("DDC_APP") {
        Some(p) => PathBuf::from(p),
        None => std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(format!("ddc-app{}", std::env::consts::EXE_SUFFIX)),
    };
    if !app.is_file() {
        return Err(format!("no editor at {}: open the file from the editor", app.display()));
    }
    let mut c = std::process::Command::new(&app);
    c.arg(file).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    detach(&mut c);
    c.spawn().map(|_| ()).map_err(|e| format!("{}: {e}", app.display()))
}

#[cfg(windows)]
fn detach(c: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
        fn SetHandleInformation(h: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
    }
    // the editor must not hold the caller's pipes: an agent would wait until the window closes
    for which in [-10i32, -11, -12] {
        // SAFETY: both calls only look a handle up; a bad one is refused.
        unsafe { SetHandleInformation(GetStdHandle(which as u32), 1, 0) };
    }
    // a process group of its own, no console
    c.creation_flags(0x0000_0200 | 0x0000_0008);
}

#[cfg(not(windows))]
fn detach(c: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    c.process_group(0);
}

/// Returns (stdout text, exit code).
pub fn run(a: &Args, json_out: bool, _quiet: bool) -> (String, i32) {
    let d = match deliver(a) {
        Ok(d) => d,
        Err(e) if json_out => {
            return (json!({"schema": LOG_SCHEMA, "command": "deliver", "exit": EXIT_FAILED, "error": e}).to_string(), EXIT_FAILED)
        }
        Err(e) => return (crate::error_line("deliver", &e), EXIT_FAILED),
    };
    let project = d.files[0].clone();
    let opened = a.open.then(|| open_in_editor(&project));
    let code = if matches!(opened, Some(Err(_))) { EXIT_PARTIAL } else { EXIT_OK };
    // older attempts beside it are what a person opens by mistake
    let others: Vec<String> = std::fs::read_dir(project.parent().unwrap_or(Path::new(".")))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ddc") && !d.files.iter().any(|f| export::same_file(f, p)))
        .map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned())
        .collect();
    if json_out {
        let (pictures, not_drawn) = crate::check::look(&project);
        let v = json!({
            "pictures": pictures.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>(),
            "not_drawn": not_drawn,
            "schema": LOG_SCHEMA, "command": "deliver", "exit": code,
            "project": project.to_string_lossy(),
            "files": d.files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>(),
            "warnings": d.warnings, "other_projects_in_folder": others,
            "opened": matches!(opened, Some(Ok(()))),
            "open_error": opened.and_then(Result::err),
        });
        return (v.to_string(), code);
    }
    let (pictures, not_drawn) = crate::check::look(&project);
    let mut text = String::new();
    for w in &d.warnings {
        text += &format!("warning: {w}\n");
    }
    for f in d.files.iter().skip(1) {
        text += &format!("written: {}\n", f.display());
    }
    if !others.is_empty() {
        text += &format!("note: the folder also holds other projects ({}): tell the person which file is the result\n", others.join(", "));
    }
    match &opened {
        Some(Ok(())) => text += "opened in the editor\n",
        Some(Err(e)) => text += &format!("not opened: {e}\n"),
        None => {}
    }
    if !pictures.is_empty() {
        text += "open these pictures and look before you call the work right:\n";
        for p in &pictures {
            text += &format!("  {}\n", p.display());
        }
    }
    for e in &not_drawn {
        text += &format!("not drawn: {e}\n");
    }
    text += &format!("project:\n{}\n", project.display());
    (text, code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<OsString> {
        s.split_whitespace().map(OsString::from).collect()
    }

    #[test]
    fn deliver_arguments_parse_and_name_the_files() {
        let (a, json, _) = parse(&words("in.ddc --to out --export pdf --export ifc4 --open --json")).unwrap();
        assert!(a.open && json && a.exports.len() == 2);
        assert!(parse(&words("in.ddc")).unwrap_err().contains("--to"));
        assert!(parse(&words("a.ddc b.ddc --to d")).unwrap_err().contains("one project"));
        assert!(parse(&words("a.ddc --to d --name x/y")).unwrap_err().contains("--name"));
        assert_eq!(file_of("h", "ifc4").unwrap().1, "h.ifc");
        assert_eq!(file_of("h", "estimate").unwrap().1, "h-estimate.xlsx");
        assert!(file_of("h", "ddc:1.7").is_err());
    }
}
