// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Version history of a project file: every successful save keeps a copy in
//! `_ddc_backup/<name>.versions/<ms>-<content hash>.ddc`, beside the `.prev` of the save
//! pipeline. A save whose content did not change keeps none. Copies are thinned: all of the last
//! day, the newest of each day for 30 days, never more than a count and a size cap. Restore keeps
//! the current file as a version first, so restoring that one undoes it.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::Error;

/// Folder beside the project that holds its kept copies.
pub const BACKUP_DIR: &str = "_ddc_backup";
const DAY_MS: i64 = 86_400_000;

/// One kept version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub path: PathBuf,
    /// When it was kept, ms since the Unix epoch.
    pub at_ms: i64,
    /// Content hash (`Model::content_hash`), when it could be read.
    pub hash: Option<u64>,
    pub bytes: u64,
}

/// What thinning keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keep {
    /// Every version younger than this is kept.
    pub all_ms: i64,
    /// After that, the newest version of each day, for this many days.
    pub daily: i64,
    pub max_count: usize,
    pub max_bytes: u64,
}

impl Default for Keep {
    fn default() -> Self {
        Keep {
            all_ms: DAY_MS,
            daily: 30,
            max_count: 200,
            max_bytes: 2 << 30,
        }
    }
}

/// Result of [`record`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recorded {
    /// `None`: the content equals the newest version.
    pub added: Option<Version>,
    pub removed: Vec<PathBuf>,
}

fn file_name(project: &Path) -> Result<String, Error> {
    project
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| Error::Invalid(format!("{} has no file name", project.display())))
}

fn folder(project: &Path) -> &Path {
    project
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// `<folder>/_ddc_backup/<name>.versions`.
pub fn versions_dir(project: &Path) -> PathBuf {
    let name = project
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    folder(project).join(BACKUP_DIR).join(format!("{name}.versions"))
}

fn parse(name: &str) -> Option<(i64, Option<u64>)> {
    let stem = name.strip_suffix(".ddc")?;
    let (ms, hash) = match stem.split_once('-') {
        Some((ms, h)) if h.len() == 16 => (ms, Some(u64::from_str_radix(h, 16).ok()?)),
        Some(_) => return None,
        None => (stem, None),
    };
    if ms.is_empty() || !ms.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((ms.parse().ok()?, hash))
}

/// When the kept version at `path` was kept (ms since the Unix epoch), from its file name.
pub fn kept_at(path: &Path) -> Option<i64> {
    parse(&path.file_name()?.to_string_lossy()).map(|(ms, _)| ms)
}

fn name_of(at_ms: i64, hash: Option<u64>) -> String {
    match hash {
        Some(h) => format!("{at_ms}-{h:016x}.ddc"),
        None => format!("{at_ms}.ddc"),
    }
}

/// Kept versions of `project`, newest first. No folder: none.
pub fn list(project: &Path) -> Result<Vec<Version>, Error> {
    let dir = versions_dir(project);
    let rd = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    let mut out = vec![];
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((at_ms, hash)) = parse(&name) else {
            continue;
        };
        let Ok(m) = e.metadata() else { continue };
        if m.is_file() {
            out.push(Version { path: e.path(), at_ms, hash, bytes: m.len() });
        }
    }
    out.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| b.path.cmp(&a.path)));
    Ok(out)
}

/// Content hash of a project file on disk, read only.
pub fn file_hash(path: &Path) -> Result<u64, Error> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    crate::compare::content_hash_db(&db)
}

/// Why versions cannot be kept beside `project`, in words; `None` when they can.
pub fn blocked(project: &Path) -> Option<String> {
    probe(project).map(|e| refusal(&versions_dir(project), &e))
}

/// The error a write into the versions folder of `project`, or beside the project file, meets;
/// `None` when both can be written (a restore replaces the project file itself).
/// It probes the deepest folder that exists, so looking creates nothing.
pub fn probe(project: &Path) -> Option<std::io::Error> {
    let dir = versions_dir(project);
    let base = folder(project);
    let at = [dir.as_path(), dir.parent().unwrap_or(base), base]
        .into_iter()
        .find(|d| d.is_dir())
        .unwrap_or(base);
    write_error(at).or_else(|| if at == base { None } else { write_error(base) })
}

fn write_error(at: &Path) -> Option<std::io::Error> {
    let probe = at.join(format!(".ddc-probe-{}", crate::process_id()));
    let res = fs::OpenOptions::new().write(true).create_new(true).open(&probe);
    let _ = fs::remove_file(&probe);
    res.err()
}

/// An I/O failure in the versions folder, in words: what, where, what would help.
pub fn refusal(dir: &Path, e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    let place = dir.display();
    match e.kind() {
        K::PermissionDenied | K::ReadOnlyFilesystem => format!(
            "the folder {place} is read-only: versions cannot be kept there. Save the project to a folder you can write to"
        ),
        K::StorageFull => format!("the disk of {place} is full: no version could be kept"),
        _ => format!("versions cannot be kept in {place}: {e}"),
    }
}

fn io_words(dir: &Path, e: Error) -> Error {
    match e {
        Error::Io(io) => Error::Invalid(refusal(dir, &io)),
        e => e,
    }
}

/// Puts a copy of `src` under a free name in the versions folder of `project`: through a temp
/// file, checked and synced, then renamed, so a crash leaves no half version.
fn keep_copy(src: &Path, project: &Path, at_ms: i64, hash: Option<u64>) -> Result<Version, Error> {
    let dir = versions_dir(project);
    fs::create_dir_all(&dir).map_err(|e| Error::Invalid(refusal(&dir, &e)))?;
    let mut at = at_ms;
    while dir.join(name_of(at, None)).exists() || list_has(&dir, at) {
        at += 1;
    }
    let path = dir.join(name_of(at, hash));
    let db = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    crate::project::safe_write(&db, &path, &mut |_, _| Ok(())).map_err(|e| io_words(&dir, e))?;
    drop(db);
    let bytes = fs::metadata(&path)?.len();
    Ok(Version { path, at_ms: at, hash, bytes })
}

/// A version kept at exactly `at` already (with any hash).
fn list_has(dir: &Path, at: i64) -> bool {
    let pre = format!("{at}-");
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with(&pre))
}

/// Keeps the saved `project` as a version unless its content equals the newest one, then thins.
pub fn record(project: &Path, now_ms: i64, keep: &Keep) -> Result<Recorded, Error> {
    if !project.is_file() {
        return Err(Error::Invalid(format!("{} is not a saved file", project.display())));
    }
    file_name(project)?;
    let hash = file_hash(project).ok();
    let had = list(project)?;
    if hash.is_some() && had.first().is_some_and(|v| v.hash == hash) {
        return Ok(Recorded::default());
    }
    let v = keep_copy(project, project, now_ms, hash)?;
    let removed = prune(project, now_ms, keep)?;
    Ok(Recorded { added: Some(v), removed })
}

/// Removes the versions thinning drops; returns them.
pub fn prune(project: &Path, now_ms: i64, keep: &Keep) -> Result<Vec<PathBuf>, Error> {
    let all = list(project)?;
    let gone = thin(&all, now_ms, keep);
    for p in &gone {
        let _ = fs::remove_file(p);
    }
    Ok(gone)
}

/// The versions `keep` drops (pure): all younger than `all_ms`, then the newest per day for
/// `daily` days; past `max_count` and `max_bytes` the oldest go. The newest always stays.
pub fn thin(list: &[Version], now_ms: i64, keep: &Keep) -> Vec<PathBuf> {
    let mut v: Vec<&Version> = list.iter().collect();
    v.sort_by(|a, b| b.at_ms.cmp(&a.at_ms));
    let mut kept: Vec<&Version> = vec![];
    let mut days = std::collections::HashSet::new();
    for (i, x) in v.iter().enumerate() {
        let age = now_ms.saturating_sub(x.at_ms).max(0);
        let stays = if i == 0 || age < keep.all_ms {
            true
        } else {
            let day = age / DAY_MS;
            day <= keep.daily && days.insert(day)
        };
        if stays {
            kept.push(x);
        }
    }
    kept.truncate(keep.max_count.max(1));
    let mut total: u64 = kept.iter().map(|x| x.bytes).sum();
    while kept.len() > 1 && total > keep.max_bytes {
        if let Some(x) = kept.pop() {
            total -= x.bytes;
        }
    }
    v.iter()
        .filter(|x| !kept.iter().any(|k| k.path == x.path))
        .map(|x| x.path.clone())
        .collect()
}

/// Puts `version` back as `project`. The current file is kept as a version first (also when its
/// content equals a kept one, so the step back is always the newest); returns that version.
pub fn restore(project: &Path, version: &Path, now_ms: i64, keep: &Keep) -> Result<Version, Error> {
    let dir = versions_dir(project);
    let inside = version.parent().is_some_and(|p| same_dir(p, &dir));
    if !inside || !version.is_file() {
        return Err(Error::Invalid(format!(
            "{} is not a kept version of {}",
            version.display(),
            project.display()
        )));
    }
    if !project.is_file() {
        return Err(Error::Invalid(format!("{} is not a saved file", project.display())));
    }
    let src = Connection::open_with_flags(version, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    crate::file::quick(&src).map_err(|e| Error::Invalid(format!("the version is damaged: {e}")))?;
    let hash = file_hash(project).ok();
    let kept = keep_copy(project, project, now_ms, hash)?;
    crate::project::safe_write(&src, project, &mut |_, _| Ok(()))
        .map_err(|e| io_words(folder(project), e))?;
    drop(src);
    let _ = prune(project, now_ms, keep);
    Ok(kept)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests;
