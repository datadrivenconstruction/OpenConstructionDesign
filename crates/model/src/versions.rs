// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Version history of a project file: every successful save keeps a copy in
//! `_ddc_backup/<name>.versions/<ms>-<content hash>.ddc`, beside the `.prev` of the save
//! pipeline. A save whose content did not change keeps none. Copies are thinned: all of the last
//! day, the newest of each day for 30 days, never more than a count and a size cap. Restore keeps
//! the current file as a version first, so restoring that one undoes it. A named snapshot
//! carries a note (name, author, message) in a `.json` beside its copy; thinning never drops it.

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
    /// Name, author and message of a named snapshot; `None` for an automatic one.
    pub note: Option<Note>,
}

/// What a named snapshot says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Note {
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub message: String,
}

/// Longest snapshot name, in characters.
pub const NAME_MAX: usize = 120;
/// Longest snapshot message, in characters.
pub const MESSAGE_MAX: usize = 4000;

impl Note {
    /// Trimmed copy; refused when the name is empty or a field is too long.
    pub fn checked(&self) -> Result<Note, Error> {
        let n = Note {
            name: self.name.trim().to_string(),
            author: self.author.trim().to_string(),
            message: self.message.trim().to_string(),
        };
        if n.name.is_empty() {
            return Err(Error::Invalid("a snapshot needs a name".into()));
        }
        if n.name.chars().count() > NAME_MAX || n.author.chars().count() > NAME_MAX {
            return Err(Error::Invalid(format!("name and author take at most {NAME_MAX} characters")));
        }
        if n.message.chars().count() > MESSAGE_MAX {
            return Err(Error::Invalid(format!("the message takes at most {MESSAGE_MAX} characters")));
        }
        Ok(n)
    }
}

/// The `.json` beside a kept copy that holds its note.
pub fn note_path(version: &Path) -> PathBuf {
    version.with_extension("json")
}

fn read_note(version: &Path) -> Option<Note> {
    let text = fs::read_to_string(note_path(version)).ok()?;
    serde_json::from_str::<Note>(&text).ok().filter(|n| !n.name.trim().is_empty())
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
    Some((ms.parse::<i64>().ok().filter(|t| *t <= crate::file::LAST_STAMP_MS)?, hash))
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
            let note = read_note(&e.path());
            out.push(Version { path: e.path(), at_ms, hash, bytes: m.len(), note });
        }
    }
    out.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| b.path.cmp(&a.path)));
    Ok(out)
}

/// Files with a version's name whose time cannot be one (path, bytes). No list shows them and
/// thinning leaves them alone; a rescue offers them.
pub fn undated(project: &Path) -> Vec<(PathBuf, u64)> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let hash = |h: &str| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit());
    let named = |n: &str| {
        n.strip_suffix(".ddc").is_some_and(|s| s.split_once('-').map_or(digits(s), |(ms, h)| digits(ms) && hash(h)))
    };
    let mut out: Vec<(PathBuf, u64)> = fs::read_dir(versions_dir(project))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            named(&name) && parse(&name).is_none()
        })
        .filter_map(|e| e.metadata().ok().filter(fs::Metadata::is_file).map(|m| (e.path(), m.len())))
        .collect();
    out.sort();
    out
}

/// Content hash of a project file on disk, read only.
pub fn file_hash(path: &Path) -> Result<u64, Error> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    crate::compare::content_hash_db(&db)
}

/// `v` holds the content of `project`, whose hash is `hash`. A version an older release kept has
/// the text hash in its name; it is compared by that one, or an update would add a second copy.
fn holds(v: &Version, project: &Path, hash: Option<u64>) -> bool {
    let open = |p: &Path| Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY);
    let old = || -> Result<bool, Error> {
        let stamped: bool = open(&v.path)?.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key = ?1)",
            [crate::file::CHECKSUM_KEY],
            |r| r.get(0),
        )?;
        Ok(stamped && v.hash == Some(crate::compare::text_hash(&open(project)?, crate::compare::content_meta_key)?))
    };
    hash.is_some() && v.hash.is_some() && (v.hash == hash || old().unwrap_or(false))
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
    Ok(Version { path, at_ms: at, hash, bytes, note: None })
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
    if had.first().is_some_and(|v| holds(v, project, hash)) {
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
        let _ = fs::remove_file(note_path(p));
    }
    Ok(gone)
}

/// The versions `keep` drops (pure): all younger than `all_ms`, then the newest per day for
/// `daily` days; past `max_count` and `max_bytes` the oldest go. The newest always stays, and so
/// does every named snapshot (it counts toward neither cap).
pub fn thin(list: &[Version], now_ms: i64, keep: &Keep) -> Vec<PathBuf> {
    let mut v: Vec<&Version> = list.iter().filter(|x| x.note.is_none()).collect();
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
    let inside = version.parent().is_some_and(|p| same_file(p, &dir));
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
    crate::schema::refuse_newer(&src)?;
    let hash = file_hash(project).ok();
    let kept = keep_copy(project, project, now_ms, hash)?;
    crate::project::safe_write(&src, project, &mut |_, _| Ok(()))
        .map_err(|e| io_words(folder(project), e))?;
    drop(src);
    let _ = prune(project, now_ms, keep);
    Ok(kept)
}

/// Keeps the saved `project` as a named snapshot. When the newest version holds the same content
/// and has no name yet, it gets the note instead of a second copy.
pub fn snapshot(project: &Path, now_ms: i64, note: &Note, keep: &Keep) -> Result<Version, Error> {
    let note = note.checked()?;
    if !project.is_file() {
        return Err(Error::Invalid(format!("{} is not a saved file", project.display())));
    }
    file_name(project)?;
    let hash = file_hash(project).ok();
    let had = list(project)?;
    let mut v = match had.into_iter().next() {
        Some(v) if v.note.is_none() && holds(&v, project, hash) => v,
        _ => keep_copy(project, project, now_ms, hash)?,
    };
    write_note(&v.path, &note)?;
    v.note = Some(note);
    let _ = prune(project, now_ms, keep);
    Ok(v)
}

/// Names, renames or re-describes a kept version of `project`.
pub fn set_note(project: &Path, version: &Path, note: &Note) -> Result<Version, Error> {
    let note = note.checked()?;
    let mut v = list(project)?
        .into_iter()
        .find(|v| same_file(&v.path, version))
        .ok_or_else(|| not_kept(project, version))?;
    write_note(&v.path, &note)?;
    v.note = Some(note);
    Ok(v)
}

fn write_note(version: &Path, note: &Note) -> Result<(), Error> {
    let text = serde_json::to_string_pretty(note).map_err(|e| Error::Invalid(e.to_string()))?;
    let at = note_path(version);
    let tmp = at.with_extension("json.tmp");
    let put = || {
        fs::write(&tmp, text)?;
        fs::OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
        fs::rename(&tmp, &at)
    };
    put().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        Error::Invalid(refusal(folder(&at), &e))
    })
}

fn not_kept(project: &Path, version: &Path) -> Error {
    Error::Invalid(format!(
        "{} is not a kept version of {}",
        version.display(),
        project.display()
    ))
}

/// Starts a new project at `target` from a kept version of `project`; the project and the
/// version stay as they are. An existing `target` is refused, never overwritten.
pub fn branch(project: &Path, version: &Path, target: &Path) -> Result<PathBuf, Error> {
    if !list(project)?.iter().any(|v| same_file(&v.path, version)) {
        return Err(not_kept(project, version));
    }
    if target.exists() {
        return Err(Error::Invalid(format!("{} exists already; pick a new name", target.display())));
    }
    if same_file(target, project) {
        return Err(Error::Invalid("a branch needs a new file name".into()));
    }
    let src = Connection::open_with_flags(version, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    crate::file::quick(&src).map_err(|e| Error::Invalid(format!("the version is damaged: {e}")))?;
    crate::schema::refuse_newer(&src)?;
    crate::project::safe_write(&src, target, &mut |_, _| Ok(()))
        .map_err(|e| io_words(folder(target), e))?;
    Ok(target.to_path_buf())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

pub mod qty;

#[cfg(test)]
mod tests;
