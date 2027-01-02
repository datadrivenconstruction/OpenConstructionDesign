// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Files between the person and the page: a chosen or dropped file becomes a path of
//! `ddc_model::fs`, an export written into [`downloads`] becomes a download, and a project save
//! goes to the file the person picked where the browser can write files (File System Access).

use std::path::{Path, PathBuf};

use ddc_model::source::file::SourceFile;

use crate::shell::EditorApp;

/// Where a project save goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// The file the person picked; the next Save writes it again.
    File(String),
    /// The browser's download folder: the page learns only that the download began.
    Download(String),
    Cancelled,
}

#[cfg(test)]
thread_local! {
    /// Tests: a save goes to a file the person picked, not to a download.
    pub(crate) static PICKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: what the next file chooser of the page answers with; `None` is a cancel.
    pub(crate) static CHOICE: std::cell::RefCell<Option<Vec<PathBuf>>> = const { std::cell::RefCell::new(None) };
}

/// Largest file read into the page, bytes: the page has 4 GB at most, and a reader needs several
/// times the file's size.
pub const MAX_READ: u64 = 1 << 30;

/// Largest model file the import worker takes: browsers hand over at most 2 GB in one piece.
pub const MAX_WORKER: u64 = 2_000_000_000;

/// Formats read by the import worker straight from the browser's file, without a copy in the page.
pub fn heavy(path: &Path) -> bool {
    let e = crate::open::decide::ext(path);
    matches!(e.as_str(), "ifc" | "ifczip") || ddc_io::meshx::READ_EXTS.contains(&e.as_str())
}

/// Folder whose files are handed over as downloads; shown in messages.
pub fn downloads() -> PathBuf {
    if cfg!(target_arch = "wasm32") {
        return PathBuf::from("Downloads");
    }
    // tests play the page on the desktop, each thread on its own
    let t = format!("{:?}", std::thread::current().id()).replace(['(', ')'], "");
    let d = ddc_model::temp_dir().join(format!("ddc_downloads_{}_{t}", ddc_model::process_id()));
    let _ = ddc_model::fs::create_dir_all(&d);
    d
}

/// The path a save dialog answers with in the page: the suggested name, with the first type's
/// extension when the name has none.
pub fn download_path(name: &str, exts: &[String]) -> PathBuf {
    let name = name.trim().replace(['/', '\\'], "_");
    let p = downloads().join(if name.is_empty() { "export" } else { &name });
    match exts.first() {
        Some(e) if p.extension().is_none() => p.with_extension(e),
        _ => p,
    }
}

#[cfg(target_arch = "wasm32")]
fn written() -> Vec<PathBuf> {
    ddc_model::webfs::files_in(&downloads())
}

#[cfg(not(target_arch = "wasm32"))]
fn written() -> Vec<PathBuf> {
    std::fs::read_dir(downloads()).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

/// Once per frame: what an export finished writing goes to the person. Temporary files of a running
/// export stay.
pub fn deliver(a: &mut EditorApp) {
    for p in written() {
        let name = shown(&p);
        if name.starts_with('.') || name.ends_with(".part") || name.contains(".tmp") {
            continue;
        }
        let r = ddc_model::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| crate::web_files::download(&name, &b));
        let _ = ddc_model::fs::remove_file(&p);
        if let Err(e) = r {
            a.ed.status = Some(a.sh.cat.tf("mx.failed", &[("fmt", &name), ("error", &e)]));
        }
    }
}

fn shown(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn too_big_text(a: &EditorApp, path: &Path, size: u64, max: u64) -> String {
    let mb = |n: u64| (n >> 20).to_string();
    a.sh.cat.tf("web_files.too_big", &[("name", &shown(path)), ("size", &mb(size)), ("max", &mb(max))])
}

/// Says that the page cannot hold `path` and what to do.
pub fn too_big(a: &mut EditorApp, path: &Path, size: u64, max: u64) {
    let msg = too_big_text(a, path, size, max);
    a.ed.status = Some(msg.clone());
    a.sh.toasts.push(ddc_ui::notify::Level::Warning, msg, None);
}

#[cfg(target_arch = "wasm32")]
#[path = "web_io/page.rs"]
mod imp;

/// The desktop never comes here; tests that play the page get downloads and no dialogs.
#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;

    pub fn place(
        a: &mut EditorApp,
        _project: u64,
        name: String,
        _ask: bool,
        then: impl FnOnce(&mut EditorApp, Place) + Send + 'static,
    ) {
        #[cfg(test)]
        if PICKS.with(std::cell::Cell::get) {
            return then(a, Place::File(name));
        }
        then(a, Place::Download(name));
    }

    pub fn put(
        a: &mut EditorApp,
        to: Place,
        bytes: Vec<u8>,
        then: impl FnOnce(&mut EditorApp, Result<(), String>) + Send + 'static,
    ) {
        let r = match to {
            Place::File(n) | Place::Download(n) => crate::web_files::download(&n, &bytes),
            Place::Cancelled => Ok(()),
        };
        then(a, r);
    }

    pub fn choose(
        a: &mut EditorApp,
        _exts: &[String],
        _many: bool,
        _lazy: bool,
        then: impl FnOnce(&mut EditorApp, Option<Vec<PathBuf>>) + Send + 'static,
    ) {
        #[cfg(test)]
        let r = CHOICE.with(|c| c.borrow_mut().take());
        #[cfg(not(test))]
        let r = None;
        then(a, r);
    }

    pub fn let_go(_held: bool) {}

    pub fn original(f: &SourceFile) -> Option<PathBuf> {
        Some(PathBuf::from(&f.path)).filter(|p| p.is_file())
    }

    pub fn unread(_: &Path) -> bool {
        false
    }

    pub fn read_then(a: &mut EditorApp, _: Vec<PathBuf>, then: impl FnOnce(&mut EditorApp, bool) + Send + 'static) {
        then(a, true);
    }

    pub fn take_dropped() -> Vec<PathBuf> {
        Vec::new()
    }

    pub fn reading(_a: &EditorApp) -> Option<crate::jobs::JobView> {
        None
    }

    pub fn stop_reading(_a: &mut EditorApp) {}
}

pub use imp::*;
