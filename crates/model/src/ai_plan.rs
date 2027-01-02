// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Dry run of an AI plan: file copies `base.db`/`work.db`,
//! row-by-row comparison via ATTACH + EXCEPT, rollback of the working copy, applying as a single
//! journal entry, stale-plan detection, new integrity violations, materials per level.
//!
//! The live model is open in WAL mode: the file copy is made by online backup without blocking UI commits.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::Mutex;
use web_time::{Duration, Instant};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::types::Value;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use crate::{Changes, ElKey, Error, Issue, Model};

/// Cache tables: changing them does not make a plan stale. `clash_item` is not listed: it holds
/// user statuses and comments, and a plan that deletes an element removes them together with the pair.
pub const PLAN_IGNORED: &[&str] = &["mesh_proto", "mesh_geo", "comp_thumb"];

/// Pages per copy step: short steps give frequent progress updates.
const BACKUP_PAGES: i32 = 2048;
/// How long to keep waiting on a busy file before giving up.
const BACKUP_BUSY: Duration = Duration::from_secs(5);
/// Steps without progress after which the copy fails: commits from other connections restart it.
const BACKUP_RESTARTS: u32 = 8;
const COPY_CHUNK: usize = 4 << 20;
/// Lock file of the copies folder: the OS releases it even if the process crashes.
const LOCK_FILE: &str = "lock.db";
/// Abandoned folders younger than this are left alone: the owner may not have taken the lock yet.
const ABANDONED_AGE: Duration = Duration::from_secs(3600);
/// The project file the copies were made from (`prepare`): the draft of a session that never
/// closed (crash, killed process) goes back to it with [`rescue_drafts`].
const SOURCE_NOTE: &str = "source.txt";
/// A crashed session's folder waits this long for its project to be opened again.
const RESCUE_WAIT: Duration = Duration::from_secs(14 * 24 * 3600);
/// Crashed copies of one project kept in temp (the newest ones); older ones go with the sweep.
const RESCUE_KEEP: usize = 3;
/// Name start of a draft given back to its project by [`rescue_drafts`].
pub const RESCUED_PREFIX: &str = "ai-draft.rescued-";
const ALIAS: &str = "ai_base";

/// How a row changed relative to the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Created,
    Changed,
    Deleted,
}

/// Column value before and after; NULL is `None`, a blob is `"blob(n)"` (with a hash when lengths are equal).
/// In a changed `meta` row the column is the setting name.
#[derive(Clone, Debug, PartialEq)]
pub struct CellDiff {
    pub col: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A table row; `owner` is the element it belongs to (table name or `kind`, id).
/// A changed row holds only the differing columns; the rowid column is not part of `cells`.
#[derive(Clone, Debug, PartialEq)]
pub struct RowDiff {
    pub table: String,
    pub rowid: i64,
    pub kind: RowKind,
    pub owner: Option<ElKey>,
    pub cells: Vec<CellDiff>,
}

impl RowDiff {
    /// A consequence of an edit rather than the edit itself (clash pairs of a deleted element).
    pub fn secondary(&self) -> bool {
        self.table == "clash_item"
    }
}

/// Differences from the base: element tables first, then the rest; within a table, by rowid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelDiff {
    pub rows: Vec<RowDiff>,
    pub truncated: bool,
}

/// Material on a level. `area` is the layer area (plan footprint for a wall, surface for a rod).
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialQty {
    pub material: String,
    pub level: i64,
    pub volume: f64,
    pub area: f64,
}

static NEXT_COPY: AtomicU64 = AtomicU64::new(0);

/// Dry-run folder `<temp>/ddc-ai-<pid>-<session>-<n>/`; deleted together with the value,
/// and an abandoned one (crash, busy file) is removed by the next `new` of any process.
#[derive(Debug)]
pub struct PlanCopies {
    pub dir: PathBuf,
    pub base: PathBuf,
    pub work: PathBuf,
    /// Mutex only keeps the type `Sync`; the connection is never used after `new`.
    lock: Mutex<Option<Connection>>,
}

impl PlanCopies {
    pub fn new(session: &str) -> Result<Self, Error> {
        let sid: String = session
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let root = crate::temp_dir();
        sweep_abandoned(&root, ABANDONED_AGE);
        let n = NEXT_COPY.fetch_add(1, AtomicOrdering::Relaxed);
        let dir = root.join(format!("ddc-ai-{}-{sid}-{n}", crate::process_id()));
        fs::create_dir_all(&dir)?;
        let lock = hold_lock(&dir)?;
        Ok(Self {
            base: dir.join("base.db"),
            work: dir.join("work.db"),
            dir,
            lock: Mutex::new(Some(lock)),
        })
    }

    /// Copies the project file in chunks plus a working copy; free space is checked beforehand. The model on `work`
    /// must be closed. The `progress` scale is shared: half for the base, half for the working copy.
    pub fn prepare(
        &self,
        source: &Path,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<(), Error> {
        let size = |p: &Path| fs::metadata(p).map_or(0, |m| m.len());
        reserve(
            &self.dir,
            2 * (size(source) + size(&sidecar(source, "-wal"))),
        )?;
        let _ = fs::write(self.dir.join(SOURCE_NOTE), source.to_string_lossy().as_bytes());
        let mut pages = 0u64;
        Model::backup_file(source, &self.base, &mut |d: u64, t: u64| {
            pages = t;
            progress(d, t * 2)
        })?;
        copy_file(&self.base, &self.work, &mut |d: u64, t: u64| {
            let part = if t == 0 {
                pages
            } else {
                (u128::from(d) * u128::from(pages) / u128::from(t)) as u64
            };
            progress(pages + part, pages * 2)
        })
    }

    /// A ready in-memory project snapshot (`Model::snapshot_to`) becomes the base.
    pub fn adopt(&self, snapshot: &Path) -> Result<(), Error> {
        remove_sidecars(&self.base)?;
        if fs::rename(snapshot, &self.base).is_err() {
            copy_file(snapshot, &self.base, &mut keep_going)?;
        }
        self.reset_work()
    }

    /// Recreates the working copy from the base. The model on `work` must be closed (`drop`): the old `-wal`
    /// would corrupt the new copy, so failing to delete it is an error and the previous copy stays intact.
    pub fn reset_work(&self) -> Result<(), Error> {
        copy_file(&self.base, &self.work, &mut keep_going)
    }

    /// The working copy becomes the base (the plan is already applied). Connections to the base must be closed
    /// and `work` must have no other connections: a busy journal is an error and the base stays as it was.
    pub fn promote_work(&self, work: &Model) -> Result<(), Error> {
        // a busy log is a result row, not an error: the file would miss the last frames
        let busy: i64 = work
            .db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        if busy != 0 {
            return Err(Error::Invalid(
                "plan copy: the log of the work copy is in use".into(),
            ));
        }
        copy_file(&self.work, &self.base, &mut keep_going)
    }
}

impl Drop for PlanCopies {
    fn drop(&mut self) {
        // an open lock file would keep the folder on Windows
        if let Ok(lock) = self.lock.get_mut() {
            *lock = None;
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Where a session's two plan copies live: files on desktop (`PlanCopies`), memory in the
/// browser build (`MemCopies`). `base`/`work` open with `Model::open_copy` and ATTACH alike.
pub trait CopyStore: Send + Sync + std::fmt::Debug {
    fn base(&self) -> &Path;
    fn work(&self) -> &Path;
    /// The folder for further scratch files (options, agents' dry runs); `None` in memory.
    fn dir(&self) -> Option<&Path>;
    fn prepare(
        &self,
        source: &Path,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<(), Error>;
    fn adopt(&self, snapshot: &Path) -> Result<(), Error>;
    /// The bytes of a model file (`Model::to_bytes`) become the base, the work copy follows.
    fn adopt_bytes(&self, bytes: &[u8]) -> Result<(), Error>;
    fn reset_work(&self) -> Result<(), Error>;
    fn promote_work(&self, work: &Model) -> Result<(), Error>;
}

impl CopyStore for PlanCopies {
    fn base(&self) -> &Path {
        &self.base
    }
    fn work(&self) -> &Path {
        &self.work
    }
    fn dir(&self) -> Option<&Path> {
        Some(&self.dir)
    }
    fn prepare(
        &self,
        source: &Path,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<(), Error> {
        PlanCopies::prepare(self, source, progress)
    }
    fn adopt(&self, snapshot: &Path) -> Result<(), Error> {
        PlanCopies::adopt(self, snapshot)
    }
    fn adopt_bytes(&self, bytes: &[u8]) -> Result<(), Error> {
        let from = conn_of_bytes(bytes)?;
        remove_sidecars(&self.base)?;
        let tmp = sidecar(&self.base, ".part");
        let _ = fs::remove_file(&tmp);
        match backup_pages(&from, &tmp, &mut keep_going) {
            Ok(_) => install(&tmp, &self.base)?,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
        PlanCopies::reset_work(self)
    }
    fn reset_work(&self) -> Result<(), Error> {
        PlanCopies::reset_work(self)
    }
    fn promote_work(&self, work: &Model) -> Result<(), Error> {
        PlanCopies::promote_work(self, work)
    }
}

/// The copies as shared in-memory databases (SQLite `memdb`): no file is ever written. Their
/// names are URIs that `Model::open_copy`, ATTACH and the backup API open like paths; a copy
/// lives while its keeper connection is open, so both go when the value drops.
#[derive(Debug)]
pub struct MemCopies {
    base: PathBuf,
    work: PathBuf,
    keep: Mutex<Vec<Connection>>,
}

impl MemCopies {
    pub fn new(session: &str) -> Result<Self, Error> {
        let sid: String = session
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let n = NEXT_COPY.fetch_add(1, AtomicOrdering::Relaxed);
        let name = |f: &str| PathBuf::from(format!("file:/ddc-ai-{sid}-{n}/{f}.db?vfs=memdb"));
        let (base, work) = (name("base"), name("work"));
        let keep = vec![Connection::open(&base)?, Connection::open(&work)?];
        Ok(Self {
            base,
            work,
            keep: Mutex::new(keep),
        })
    }

    fn fill_base(
        &self,
        from: &Connection,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<(), Error> {
        if !backup_pages(from, &self.base, progress)? {
            return Err(Error::Invalid("model copy cancelled".into()));
        }
        Ok(())
    }
}

/// A memory copy's name (`MemCopies`): it opens like a file but is none.
pub fn is_memory_copy(p: &Path) -> bool {
    p.to_str()
        .is_some_and(|s| s.starts_with("file:/") && s.ends_with("?vfs=memdb"))
}

impl CopyStore for MemCopies {
    fn base(&self) -> &Path {
        &self.base
    }
    fn work(&self) -> &Path {
        &self.work
    }
    fn dir(&self) -> Option<&Path> {
        None
    }
    fn prepare(
        &self,
        source: &Path,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<(), Error> {
        if !source.is_file() {
            return Err(Error::Invalid(format!("no model file: {}", source.display())));
        }
        let mut from = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        hold_snapshot(&from)?;
        // memdb has no write-ahead log and cannot open a page copy of a WAL file: that one goes
        // through its bytes, whose header `conn_of_bytes` rewrites
        let mode: String = from.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
        if mode.eq_ignore_ascii_case("wal") {
            let bytes = from.serialize(rusqlite::MAIN_DB)?;
            self.fill_base(&conn_of_bytes(&bytes)?, progress)?;
        } else {
            self.fill_base(&from, progress)?;
        }
        drop(from);
        self.reset_work()
    }
    fn adopt(&self, snapshot: &Path) -> Result<(), Error> {
        let from = Connection::open_with_flags(snapshot, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        self.fill_base(&from, &mut keep_going)?;
        drop(from);
        // as the file copies take the snapshot over: it never outlives the adoption
        let _ = fs::remove_file(snapshot);
        self.reset_work()
    }
    fn adopt_bytes(&self, bytes: &[u8]) -> Result<(), Error> {
        self.fill_base(&conn_of_bytes(bytes)?, &mut keep_going)?;
        self.reset_work()
    }
    fn reset_work(&self) -> Result<(), Error> {
        let from = Connection::open(&self.base)?;
        if !backup_pages(&from, &self.work, &mut keep_going)? {
            return Err(Error::Invalid("model copy cancelled".into()));
        }
        Ok(())
    }
    fn promote_work(&self, work: &Model) -> Result<(), Error> {
        self.fill_base(&work.db, &mut keep_going)
    }
}

impl Drop for MemCopies {
    fn drop(&mut self) {
        if let Ok(k) = self.keep.get_mut() {
            k.clear();
        }
    }
}

/// An in-memory connection holding the bytes of a model file (a WAL header is read as rollback).
fn conn_of_bytes(bytes: &[u8]) -> Result<Connection, Error> {
    if !bytes.starts_with(b"SQLite format 3\0") || bytes.len() < 100 {
        return Err(Error::Corrupt("not a model file".into()));
    }
    let mut buf = bytes.to_vec();
    for b in &mut buf[18..20] {
        if *b == 2 {
            *b = 1;
        }
    }
    let mut db = Connection::open_in_memory()?;
    db.deserialize_read_exact(rusqlite::MAIN_DB, &buf[..], buf.len(), false)
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    Ok(db)
}

fn keep_going(_: u64, _: u64) -> bool {
    true
}

/// Lock on the copies folder until the connection closes or the process ends.
fn hold_lock(dir: &Path) -> Result<Connection, Error> {
    let c = Connection::open(dir.join(LOCK_FILE))?;
    c.execute_batch("PRAGMA journal_mode=MEMORY; BEGIN EXCLUSIVE;")?;
    Ok(c)
}

fn owner_gone(lock: &Path) -> bool {
    let Ok(c) = Connection::open(lock) else {
        return false;
    };
    if c.busy_timeout(Duration::ZERO).is_err() {
        return false;
    }
    let free = c.execute_batch("BEGIN EXCLUSIVE").is_ok();
    if free {
        let _ = c.execute_batch("ROLLBACK");
    }
    free
}

/// Copy folders whose owner no longer holds the lock (process crashed). Without a lock file it is not ours.
fn sweep_abandoned(root: &Path, min_age: Duration) {
    let Ok(dirs) = fs::read_dir(root) else {
        return;
    };
    for e in dirs.flatten() {
        if !e.file_name().to_string_lossy().starts_with("ddc-ai-") {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().unwrap_or_default() >= min_age);
        let dir = e.path();
        let lock = dir.join(LOCK_FILE);
        if old && lock.is_file() && !awaits_rescue(&dir) && owner_gone(&lock) {
            let _ = fs::remove_dir_all(&dir);
        }
    }
    trim_rescue_copies(root);
}

/// Each crash keeps two whole project copies for `RESCUE_WAIT`: of one project only the newest
/// `RESCUE_KEEP` stay, so repeated crashes do not pile up in temp.
fn trim_rescue_copies(root: &Path) {
    let Ok(dirs) = fs::read_dir(root) else {
        return;
    };
    let mut by_source: HashMap<PathBuf, Vec<(web_time::SystemTime, PathBuf)>> = HashMap::new();
    for e in dirs.flatten() {
        let dir = e.path();
        if !e.file_name().to_string_lossy().starts_with("ddc-ai-") || !dir.join(LOCK_FILE).is_file() || !awaits_rescue(&dir) {
            continue;
        }
        let when = work_mtime(&dir);
        if let Some(src) = source_of(&dir) {
            by_source.entry(src).or_default().push((when, dir));
        }
    }
    for mut list in by_source.into_values() {
        list.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, dir) in list.into_iter().skip(RESCUE_KEEP) {
            if owner_gone(&dir.join(LOCK_FILE)) {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }
}

/// The last write to a work copy: the newer of `work.db` and its `-wal`, where the edits of a
/// session that crashed before a checkpoint still sit.
fn work_mtime(dir: &Path) -> web_time::SystemTime {
    ["work.db", "work.db-wal"]
        .iter()
        .filter_map(|f| fs::metadata(dir.join(f)).and_then(|m| crate::wtime::modified(&m)).ok())
        .max()
        .unwrap_or(web_time::UNIX_EPOCH)
}

/// The project a copies folder was made from, when it noted one.
fn source_of(dir: &Path) -> Option<PathBuf> {
    let s = fs::read_to_string(dir.join(SOURCE_NOTE)).ok()?;
    (!s.is_empty()).then(|| PathBuf::from(s))
}

/// A crashed session's draft is kept until its project opens again ([`rescue_drafts`]),
/// for at most `RESCUE_WAIT`, and only while that project still exists.
fn awaits_rescue(dir: &Path) -> bool {
    let young = work_mtime(dir).elapsed().unwrap_or_default() < RESCUE_WAIT;
    young && source_of(dir).is_some_and(|p| p.is_file())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// A draft given back to its project: the copy written beside it and the elements it changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Rescued {
    pub file: PathBuf,
    pub elements: usize,
    /// When the copy was last written (ms since the epoch): which of two drafts is the newer.
    pub modified_ms: u64,
}

/// The work copies of sessions of `project` that ended without closing (a crash, an abort on
/// a failed allocation, a killed process), each written as a whole model file into `into`
/// (`ai-draft.rescued-<folder>.ddc`: the copy's log folded in, so it opens as a project);
/// newest last. A copy holding no change is dropped; one that cannot be read stays for the sweep.
///
/// No age guard: the lock is taken right after the folder is made, before `work.db` and
/// `base.db` exist, so a folder with both and a free lock is never one that is still starting.
pub fn rescue_drafts(root: &Path, project: &Path, into: &Path) -> Vec<Rescued> {
    let Ok(dirs) = fs::read_dir(root) else {
        return vec![];
    };
    let mut out: Vec<(web_time::SystemTime, Rescued)> = vec![];
    for e in dirs.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let dir = e.path();
        let (lock, work, base) = (dir.join(LOCK_FILE), dir.join("work.db"), dir.join("base.db"));
        if !name.starts_with("ddc-ai-") || !lock.is_file() || !work.is_file() || !base.is_file() {
            continue;
        }
        if !source_of(&dir).is_some_and(|p| same_file(&p, project)) || !owner_gone(&lock) {
            continue;
        }
        let when = work_mtime(&dir);
        let Ok(changed) = changed_elements(&work, &base) else {
            continue;
        };
        if changed > 0 {
            let file = into.join(format!("{RESCUED_PREFIX}{name}.ddc"));
            if Model::backup_file(&work, &file, &mut keep_going).is_err() {
                continue;
            }
            let ms = ms_of(when);
            let _ = fs::write(count_note(&file), format!("{changed} {ms}"));
            out.push((when, Rescued { file, elements: changed, modified_ms: ms }));
        }
        // a file still held open (another process) keeps the folder: never give it back twice
        if remove_dir_settled(&dir).is_err() {
            let _ = fs::remove_file(dir.join(SOURCE_NOTE));
        }
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

/// `remove_dir_all` that waits for Windows to finish deletes: a file whose handle was just closed
/// (SQLite's `-wal`/`-shm`, a scanner) stays "delete pending" briefly and keeps its folder non-empty.
#[cfg(windows)]
fn remove_dir_settled(dir: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::remove_dir_all(dir) {
            Err(_) if tries < 20 && dir.exists() => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            r => return r,
        }
    }
}

#[cfg(not(windows))]
fn remove_dir_settled(dir: &Path) -> std::io::Result<()> {
    fs::remove_dir_all(dir)
}

fn ms_of(t: web_time::SystemTime) -> u64 {
    t.duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Beside a rescued file: "<elements> <work copy's last write, ms>"; how many elements it changes, for the draft that is found again.
fn count_note(file: &Path) -> PathBuf {
    let mut n = file.as_os_str().to_owned();
    n.push(".n");
    PathBuf::from(n)
}

/// Rescued files an earlier call wrote into `into` that were never taken over (a step after
/// `rescue_drafts` failed), oldest first.
pub fn rescued_leftovers(into: &Path) -> Vec<Rescued> {
    let Ok(dirs) = fs::read_dir(into) else {
        return vec![];
    };
    let mut out: Vec<(web_time::SystemTime, Rescued)> = vec![];
    for e in dirs.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with(RESCUED_PREFIX) || !name.ends_with(".ddc") {
            continue;
        }
        let file = e.path();
        let note = fs::read_to_string(count_note(&file)).unwrap_or_default();
        let mut parts = note.split_whitespace();
        let elements = parts.next().and_then(|t| t.parse().ok()).unwrap_or(1);
        let when = e.metadata().and_then(|m| crate::wtime::modified(&m)).unwrap_or(web_time::UNIX_EPOCH);
        let modified_ms = parts.next().and_then(|t| t.parse().ok()).unwrap_or_else(|| ms_of(when));
        out.push((web_time::UNIX_EPOCH + Duration::from_millis(modified_ms), Rescued { file, elements, modified_ms }));
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

/// A rescued file was taken over or archived: its count note goes too.
pub fn forget_rescued(file: &Path) {
    let _ = fs::remove_file(count_note(file));
}

/// Elements the work copy changes relative to its base, read a page at a time.
fn changed_elements(work: &Path, base: &Path) -> Result<usize, Error> {
    let m = Model::open_copy(&work.to_string_lossy())?;
    let all = Changes { all: true, ..Changes::default() };
    let mut owners: HashSet<ElKey> = HashSet::new();
    let mut other = false;
    m.diff_pages(base, &all, 512, &mut |d: ModelDiff| {
        for r in d.rows {
            match r.owner {
                Some(k) => {
                    owners.insert(k);
                }
                None => other = true,
            }
        }
    })?;
    Ok(owners.len().max(usize::from(other)))
}

/// A full disk gives a clear error before copying: NTFS allocates space immediately (where the file is sparse,
/// the check promises nothing and the copy itself will report the error).
fn reserve(dir: &Path, bytes: u64) -> Result<(), Error> {
    let p = dir.join("reserve.tmp");
    let r = fs::File::create(&p).and_then(|f| f.set_len(bytes));
    let _ = fs::remove_file(&p);
    r.map_err(|e| Error::Invalid(format!("no temp space for {bytes} bytes: {e}")))
}

/// Chunked copy via `.part`: an interruption or cancel leaves `dst` unchanged.
fn copy_file(
    src: &Path,
    dst: &Path,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<(), Error> {
    let tmp = sidecar(dst, ".part");
    if let Err(e) = copy_chunks(src, &tmp, progress) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    install(&tmp, dst)
}

fn copy_chunks(
    src: &Path,
    tmp: &Path,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<(), Error> {
    let mut from = fs::File::open(src)?;
    let total = from.metadata()?.len();
    let mut to = fs::File::create(tmp)?;
    let mut buf = vec![0u8; COPY_CHUNK];
    let mut done = 0u64;
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        to.write_all(&buf[..n])?;
        done += n as u64;
        if !progress(done, total) {
            return Err(Error::Invalid("model copy cancelled".into()));
        }
    }
}

/// The finished `.part` takes the place of `dst`; the destination's old journal must not apply to the new file.
fn install(tmp: &Path, dst: &Path) -> Result<(), Error> {
    let done = remove_sidecars(dst).and_then(|()| Ok(fs::rename(tmp, dst)?));
    if done.is_err() {
        let _ = fs::remove_file(tmp);
    }
    done
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// A missing file is fine; any other failure (file busy) is an error.
pub(crate) fn remove_sidecars(path: &Path) -> Result<(), Error> {
    for suffix in ["-wal", "-shm", "-journal"] {
        match fs::remove_file(sidecar(path, suffix)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

/// FNV-1a 64 offset basis: the hash of no bytes.
pub const FNV1A_SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// FNV-1a 64: a short fingerprint (cards, keys, change detection), not for security.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    fnv1a_more(FNV1A_SEED, bytes)
}

/// FNV-1a 64 continued from `h`: feeding in pieces equals hashing them joined.
pub fn fnv1a_more(h: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(h, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

impl Model {
    /// Several operations as one journal entry and one file transaction: a process crash,
    /// an error or a panic in `f` leaves no part of the plan (inner operations are savepoints,
    /// `ops::scope`). No operations is an error: an undo step without an entry would undo someone else's operation.
    pub fn atomic<T>(
        &mut self,
        kind: &str,
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.atomic_in(kind, None, f, |_, _| Ok(())).map(|(v, _)| v)
    }

    /// One undo step around `f`: an error or panic in `f` undoes every journal record it wrote;
    /// on success they merge into one (kind of the first). Returns whether a record was written:
    /// none means nothing to undo. Holds no transaction, so `f` may attach files or run `atomic`.
    pub fn step<T>(
        &mut self,
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
    ) -> Result<(T, bool), Error> {
        let before = self.op_top()?;
        let part = self.group_guard.enter(&self.db, "")?;
        let run = catch_unwind(AssertUnwindSafe(|| -> Result<T, Error> {
            let v = f(&mut *self)?;
            self.even_groups(&part)?;
            Ok(v)
        }));
        self.group_guard.leave(part.back);
        let run = run.map(|r| r.and_then(|v| self.group_guard.end(&self.db, part).map(|()| v)));
        let v = match run {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                self.take_evened();
                return match self.rollback_to(before) {
                    Ok(_) => Err(e),
                    Err(u) => Err(Error::Invalid(format!("{e}; rollback failed: {u}"))),
                };
            }
            Err(panic) => {
                let _ = self.rollback_to(before);
                resume_unwind(panic)
            }
        };
        let top = self.op_top()?;
        if top > before + 1 {
            let kind: String = self.db.query_row(
                "SELECT kind FROM op WHERE seq>?1 ORDER BY seq LIMIT 1",
                [before],
                |r| r.get(0),
            )?;
            crate::ops::merge_ops(&mut self.db, &kind, before)?;
        }
        Ok((v, top > before))
    }

    /// The one `atomic` body: `prov` is written onto the merged entry, then
    /// `seal(db, (seq, stamp))` writes a side row naming it; both commit or roll back with it.
    /// Returns the result and the entry's seq.
    pub(crate) fn atomic_in<T>(
        &mut self,
        kind: &str,
        prov: Option<&crate::journal::Provenance>,
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
        seal: impl FnOnce(&Connection, (i64, i64)) -> Result<(), Error>,
    ) -> Result<(T, i64), Error> {
        if !self.db.is_autocommit() {
            return Err(Error::Invalid(
                "atomic: a transaction is already open".into(),
            ));
        }
        let _a = crate::perf::span("model.atomic");
        let before = self.op_top()?;
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let part = match self.group_guard.enter(&self.db, kind) {
            Ok(p) => p,
            Err(e) => {
                self.abandon_atomic();
                return Err(e);
            }
        };
        let back = part.back;
        let run = catch_unwind(AssertUnwindSafe(|| -> Result<(T, i64), Error> {
            let v = f(&mut *self)?;
            self.even_groups(&part)?;
            self.group_guard.end(&self.db, part)?;
            if self.op_top()? <= before {
                return Err(Error::Invalid("atomic: no operation recorded".into()));
            }
            crate::ops::merge_ops(&mut self.db, kind, before)?;
            let seq = match prov {
                Some(p) => crate::journal::stamp_top(&self.db, p)?,
                None => self.op_top()?,
            };
            seal(&self.db, self.ai_option_head()?)?;
            // a stopped recompute leaves figures of a part of the work
            if ddc_geom::cancel::before_commit() {
                return Err(Error::Cancelled);
            }
            let current = self.regen.current_in_tx(&self.tracker);
            let _c = crate::perf::span("model.atomic.commit");
            self.db.execute_batch("COMMIT")?;
            if current {
                self.regen.promote_committed(self.change_head());
            }
            // a merge inside the step could not DETACH its source files while the step was open
            crate::merge::detach(&self.db);
            Ok((v, seq))
        }));
        self.group_guard.leave(back);
        match run {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => {
                self.abandon_atomic();
                Err(e)
            }
            Err(panic) => {
                self.abandon_atomic();
                resume_unwind(panic)
            }
        }
    }

    /// ROLLBACK does not change `total_changes`, which is the cache key: anything built inside the plan must be forgotten.
    fn abandon_atomic(&mut self) {
        self.take_evened();
        if !self.db.is_autocommit() {
            let _ = self.db.execute_batch("ROLLBACK");
        }
        crate::merge::detach(&self.db);
        self.forget_built();
    }

    /// A commit given up on a stop: the change is rolled back by its owner, the step is cancelled.
    pub(crate) fn gave_up(&mut self) -> Error {
        // a held recompute is still owed
        let (held, owed) = (self.regen.held, self.regen.owed);
        self.forget_built();
        (self.regen.held, self.regen.owed) = (held, owed);
        Error::Cancelled
    }

    pub(crate) fn forget_built(&mut self) {
        crate::struct_ext::clear_stash();
        self.struct_cache = Default::default();
        self.memo = Default::default();
        self.judged = Default::default();
        // like `trial`: these may describe rows of the rolled-back ops
        self.regen = self.regen.reset();
        self.rebar_cache = Default::default();
        self.net_cache = Default::default();
        self.view_cache = Default::default();
        self.paint_cache = Default::default();
    }

    /// Number of the top operation-journal entry (0 means the journal is empty).
    pub fn op_top(&self) -> Result<i64, Error> {
        Ok(self
            .db
            .query_row("SELECT coalesce(max(seq),0) FROM op", [], |r| r.get(0))?)
    }

    /// Undoes while the top entry is newer than `seq`; returns the number of undone entries.
    pub fn rollback_to(&mut self, seq: i64) -> Result<usize, Error> {
        self.undo_to(seq)
    }

    /// The plan is stale: the live model changed after `base_head` (caches do not count), the `meta`
    /// settings changed (the current stage sets the stage of new elements), or the journal window is lost.
    pub fn plan_stale(&self, base_head: u64) -> bool {
        let ch = self.changes_since(base_head);
        ch.all || !ch.only(PLAN_IGNORED) || self.meta_written_since(base_head)
    }

    /// Rows changed after `base_head`, for checking a plan by set intersection (without the
    /// `PLAN_IGNORED` caches). A `meta` edit or a lost window yields `all`: the whole plan is stale.
    pub fn plan_changes(&self, base_head: u64) -> Changes {
        let mut ch = self.changes_since(base_head);
        if self.meta_written_since(base_head) {
            ch.all = true;
        }
        for t in PLAN_IGNORED {
            ch.rows.remove(*t);
        }
        ch
    }

    /// Integrity violations absent from `base`: only they block applying the plan.
    /// Measured values in the violation text do not distinguish it from the earlier one.
    pub fn integrity_regressions(&self, base: &[Issue]) -> Result<Vec<Issue>, Error> {
        let known: HashSet<(String, i64, String)> = base
            .iter()
            .map(|i| (i.table.clone(), i.id, problem_key(&i.problem)))
            .collect();
        let mut now = self.check_integrity()?;
        now.retain(|i| !known.contains(&(i.table.clone(), i.id, problem_key(&i.problem))));
        Ok(now)
    }

    /// A consistent chunked copy of the model file from a second connection. In WAL mode the read snapshot
    /// does not block commits of the live model and they do not restart the copy. Otherwise (a foreign file
    /// with a rollback journal) commits restart it, and after `BACKUP_RESTARTS` steps without progress it fails.
    /// `progress(done, total)` is in pages; `false` means cancel, and `dst` does not appear.
    pub fn backup_file(
        src: &Path,
        dst: &Path,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<(), Error> {
        if !src.is_file() {
            return Err(Error::Invalid(format!("no model file: {}", src.display())));
        }
        if let Some(d) = dst.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(d)?;
        }
        let from = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        hold_snapshot(&from)?;
        let tmp = sidecar(dst, ".part");
        let _ = fs::remove_file(&tmp);
        let done = backup_pages(&from, &tmp, progress);
        drop(from);
        match done {
            Ok(true) => install(&tmp, dst),
            Ok(false) => {
                let _ = fs::remove_file(&tmp);
                Err(Error::Invalid("model copy cancelled".into()))
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Copy of this model (also one held in memory) as a file `dst`, made with the backup API
    /// from the open connection; `dst` appears only when the copy is complete.
    pub fn backup_to(&self, dst: &Path) -> Result<(), Error> {
        self.backup_to_while(dst, &mut || true)
    }

    /// `backup_to` that stops between chunks of pages once `go_on` is false; `dst` does not
    /// appear then.
    pub fn backup_to_while(&self, dst: &Path, go_on: &mut dyn FnMut() -> bool) -> Result<(), Error> {
        if cfg!(target_arch = "wasm32") {
            return Ok(crate::fs::write(dst, self.to_bytes()?)?);
        }
        let tmp = sidecar(dst, ".part");
        let _ = fs::remove_file(&tmp);
        match backup_pages(self.sql(), &tmp, &mut |_: u64, _: u64| go_on()) {
            Ok(true) => install(&tmp, dst),
            Ok(false) => {
                let _ = fs::remove_file(&tmp);
                Err(Error::Invalid("model copy cancelled".into()))
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Rows differing from the `base` file, over the tables in `touched` (all tables when `all`).
    /// Compares contents rather than the journal: rows removed by REPLACE and the `WHOLE` case are visible.
    /// A row that came back after an undo with a different rowid (composite key) is not counted as a difference.
    /// `meta` is always compared (except the schema version): `Changes` does not show it.
    /// `clash_item` is compared by key, status and comment only. The journal, derived
    /// tables, caches and `ai_*` tables are not compared.
    pub fn diff_from(
        &self,
        base: &Path,
        touched: &Changes,
        limit: usize,
    ) -> Result<ModelDiff, Error> {
        let _s = crate::perf::span("model.diff_from");
        if !base.is_file() && !is_memory_copy(base) {
            return Err(Error::Invalid(format!("no base copy: {}", base.display())));
        }
        let path = base
            .to_str()
            .ok_or_else(|| Error::Invalid("non-UTF-8 path".into()))?;
        let detach = format!("DETACH DATABASE {ALIAS}");
        // a panic in an earlier diff may have left the alias attached
        let _ = self.db.execute(&detach, []);
        self.db
            .execute(&format!("ATTACH DATABASE ?1 AS {ALIAS}"), [path])?;
        let res = diff_attached(&self.db, touched, Out::new(0, limit, false)).map(|o| o.0);
        let _ = self.db.execute(&detach, []);
        res
    }

    /// [`Model::diff_from`] that reads every differing row: rows `skip..skip + limit` are kept,
    /// all of them are counted and folded into an order-free digest. Memory stays at `limit`
    /// rows, so a diff of any size is read in pages of the same order.
    pub fn diff_scan(
        &self,
        base: &Path,
        touched: &Changes,
        skip: usize,
        limit: usize,
    ) -> Result<(ModelDiff, DiffScan), Error> {
        let _s = crate::perf::span("model.diff_scan");
        if !base.is_file() && !is_memory_copy(base) {
            return Err(Error::Invalid(format!("no base copy: {}", base.display())));
        }
        let path = base
            .to_str()
            .ok_or_else(|| Error::Invalid("non-UTF-8 path".into()))?;
        let detach = format!("DETACH DATABASE {ALIAS}");
        let _ = self.db.execute(&detach, []);
        self.db
            .execute(&format!("ATTACH DATABASE ?1 AS {ALIAS}"), [path])?;
        let res = diff_attached(&self.db, touched, Out::new(skip, limit, true));
        let _ = self.db.execute(&detach, []);
        res
    }

    /// Every differing row, read once: `page` hears pages of `limit` rows in the order of
    /// [`Model::diff_scan`], the last one too (`truncated` on all but the last). Memory holds one page.
    pub fn diff_pages(
        &self,
        base: &Path,
        touched: &Changes,
        limit: usize,
        page: &mut dyn FnMut(ModelDiff),
    ) -> Result<DiffScan, Error> {
        let _s = crate::perf::span("model.diff_pages");
        if !base.is_file() && !is_memory_copy(base) {
            return Err(Error::Invalid(format!("no base copy: {}", base.display())));
        }
        let path = base
            .to_str()
            .ok_or_else(|| Error::Invalid("non-UTF-8 path".into()))?;
        let detach = format!("DETACH DATABASE {ALIAS}");
        let _ = self.db.execute(&detach, []);
        self.db
            .execute(&format!("ATTACH DATABASE ?1 AS {ALIAS}"), [path])?;
        let mut out = Out::new(0, limit.max(1), true);
        out.page = Some(page);
        let res = diff_attached(&self.db, touched, out).map(|r| r.1);
        let _ = self.db.execute(&detach, []);
        res
    }

    /// Whether every table holds the rows of `base`, the ones a diff skips too; only the two
    /// logs, of operations and of AI calls, may differ.
    pub fn same_content(&self, base: &Path) -> Result<bool, Error> {
        if !base.is_file() && !is_memory_copy(base) {
            return Err(Error::Invalid(format!("no base copy: {}", base.display())));
        }
        let path = base
            .to_str()
            .ok_or_else(|| Error::Invalid("non-UTF-8 path".into()))?;
        let detach = format!("DETACH DATABASE {ALIAS}");
        let _ = self.db.execute(&detach, []);
        self.db
            .execute(&format!("ATTACH DATABASE ?1 AS {ALIAS}"), [path])?;
        let res = same_attached(&self.db);
        let _ = self.db.execute(&detach, []);
        res
    }

    /// Volume and area by material and level (all levels when `None`), per level and material.
    /// The source is the derived quantities; components and enclosures do not store material.
    /// Elements of non-primary project options are excluded.
    pub fn material_totals(&self, level: Option<i64>) -> Result<Vec<MaterialQty>, Error> {
        self.material_totals_in(level, None)
    }

    /// Same, as seen by option `option` (see `level_totals_in`).
    pub fn material_totals_in(
        &self,
        level: Option<i64>,
        option: Option<i64>,
    ) -> Result<Vec<MaterialQty>, Error> {
        let sql = MATERIAL_SQL.replace("{HIDDEN}", &crate::stats::hidden_sql("ek", "er"));
        let mut st = self.db.prepare(&sql)?;
        let v = st
            .query_map(params![level, option], |r| {
                Ok(MaterialQty {
                    material: r.get(0)?,
                    level: r.get(1)?,
                    volume: r.get(2)?,
                    area: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }
}

const MATERIAL_SQL: &str = "
SELECT material, level, sum(v), sum(a) FROM (
    SELECT q.material AS material, e.level AS level, q.volume AS v, q.plan_area AS a,
        'wall' AS ek, e.id AS er FROM wall_qty q JOIN wall e ON e.id=q.wall
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'slab', e.id
        FROM slab_qty q JOIN slab e ON e.id=q.slab
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'roof', e.id
        FROM roof_qty q JOIN roof e ON e.id=q.roof
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'ceiling', e.id
        FROM ceiling_qty q JOIN ceiling e ON e.id=q.ceiling
    UNION ALL SELECT t.material, e.level, q.volume, q.surface, 'col', e.id FROM member_qty q
        JOIN col e ON q.kind='column' AND e.id=q.ref JOIN member_type t ON t.id=e.mtype
    UNION ALL SELECT t.material, e.level, q.volume, q.surface, 'beam', e.id FROM member_qty q
        JOIN beam e ON q.kind='beam' AND e.id=q.ref JOIN member_type t ON t.id=e.mtype
    UNION ALL SELECT e.material, e.level, q.volume, 0, 'stair', e.id
        FROM stair_qty q JOIN stair e ON e.id=q.stair
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'iso_footing', e.id FROM struct_qty q
        JOIN iso_footing e ON q.kind='footing' AND e.id=q.ref
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'strip_footing', e.id FROM struct_qty q
        JOIN strip_footing e ON q.kind='strip_footing' AND e.id=q.ref
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'raft', e.id FROM struct_qty q
        JOIN raft e ON q.kind='raft' AND e.id=q.ref
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'brace', e.id FROM struct_qty q
        JOIN brace e ON q.kind='brace' AND e.id=q.ref
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'truss', e.id FROM struct_qty q
        JOIN truss e ON q.kind='truss' AND e.id=q.ref
    UNION ALL SELECT q.material, e.level, q.volume, q.area, 'beam_system', e.id FROM struct_qty q
        JOIN beam_system e ON q.kind='beam_system' AND e.id=q.ref
    UNION ALL SELECT e.material, e.level, q.net_volume, q.area, 'solid', e.id FROM solid_qty q
        JOIN solid e ON e.id=q.solid WHERE e.void=0 AND q.error IS NULL
) WHERE (?1 IS NULL OR level=?1) AND NOT {HIDDEN}
GROUP BY material, level ORDER BY level, material";

/// In WAL an open read holds a snapshot: copy steps run against it and commits do not restart the copy.
/// With a rollback journal the same read would block commits, so there is no snapshot there.
fn hold_snapshot(from: &Connection) -> Result<(), Error> {
    let mode: String = from.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    if mode.eq_ignore_ascii_case("wal") {
        from.execute_batch("BEGIN")?;
        from.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))?;
    }
    Ok(())
}

/// `Ok(false)` means cancelled; the destination file is closed in every case.
fn backup_pages(
    from: &Connection,
    tmp: &Path,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<bool, Error> {
    let mut to = Connection::open(tmp)?;
    // a memory copy keeps its page size once made: an empty one takes the source's
    let size: i64 = from.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    to.pragma_update(None, "page_size", size)?;
    {
        let b = Backup::new(from, &mut to)?;
        let mut last_move = Instant::now();
        let (mut last_left, mut restarts) = (u64::MAX, 0u32);
        loop {
            match b.step(BACKUP_PAGES)? {
                StepResult::Done => break,
                StepResult::More => {
                    last_move = Instant::now();
                    let left = b.progress().remaining.max(0) as u64;
                    if left >= last_left {
                        restarts += 1;
                        if restarts > BACKUP_RESTARTS {
                            return Err(Error::Invalid(
                                "model copy: the file keeps changing".into(),
                            ));
                        }
                    }
                    last_left = left;
                }
                _ => {
                    if last_move.elapsed() > BACKUP_BUSY {
                        return Err(Error::Invalid("model copy: file is busy".into()));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            let p = b.progress();
            let total = p.pagecount.max(0) as u64;
            let left = p.remaining.max(0) as u64;
            if !progress(total.saturating_sub(left), total) {
                return Ok(false);
            }
        }
        let total = b.progress().pagecount.max(0) as u64;
        if !progress(total, total) {
            return Ok(false);
        }
    }
    to.close().map_err(|(_, e)| e)?;
    Ok(true)
}

/// Recomputed from elements: moving a wall would produce neighbour rows without any user edit.
const DERIVED: &[&str] = &[
    "dim_geo",
    "measure_geo",
    "measure_ref",
    "join_cache",
    "mass_cache",
    "struct_issue",
];

/// What a written copy says about its file, not about the model: checksums, writer stamp, seal.
const FILE_KEYS: &str = "'content_checksum','content_checksum_v2','writer_stamp','finite_seal','pref:figures_from'";

fn same_attached(db: &Connection) -> Result<bool, Error> {
    let tables = |schema: &str| -> Result<BTreeSet<String>, Error> {
        let log = |t: &String| matches!(t.as_str(), "op" | "ai_audit") || t.starts_with("sqlite_");
        Ok(table_names(db, schema)?.into_iter().filter(|t| !log(t)).collect())
    };
    let (now, was) = (tables("main")?, tables(ALIAS)?);
    let yes = |sql: String| db.query_row(&sql, [], |r| r.get::<_, bool>(0));
    for t in now.union(&was) {
        let same = if !was.contains(t) || !now.contains(t) {
            let side = if now.contains(t) { "main" } else { ALIAS };
            yes(format!("SELECT NOT EXISTS(SELECT 1 FROM {side}.\"{t}\")"))?
        } else {
            let rows = |side: &str| match t.as_str() {
                "meta" => format!("(SELECT * FROM {side}.meta WHERE key NOT IN ({FILE_KEYS}))"),
                _ => format!("{side}.\"{t}\""),
            };
            let (a, b) = (rows("main"), rows(ALIAS));
            yes(format!("SELECT (SELECT count(*) FROM {a}) = (SELECT count(*) FROM {b})"))?
                && yes(format!("SELECT NOT EXISTS(SELECT * FROM {a} EXCEPT SELECT * FROM {b})"))?
                && yes(format!("SELECT NOT EXISTS(SELECT * FROM {b} EXCEPT SELECT * FROM {a})"))?
        };
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Journal, derived tables and quantities, caches, service tables (gid_gen: id generations).
fn skipped(t: &str) -> bool {
    // value_src: the Apply records it after the writes the card showed
    matches!(t, "op" | "mesh_proto" | "mesh_geo" | "comp_thumb" | "value_src" | "gid_gen")
        || DERIVED.contains(&t)
        || t.ends_with("_qty")
        || t.starts_with("ai_")
        || t == "issue"
        || t.starts_with("issue_")
        || t.starts_with("sqlite_")
        || crate::calc_store::is_run_table(t)
}

/// Violation text without measured values ("3.200 > 3.000"); integers are row references and stay.
fn problem_key(p: &str) -> String {
    let c: Vec<char> = p.chars().collect();
    let mut out = String::with_capacity(p.len());
    let mut i = 0;
    while i < c.len() {
        let start = i;
        while i < c.len() && c[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            out.push(c[i]);
            i += 1;
        } else if i + 1 < c.len() && c[i] == '.' && c[i + 1].is_ascii_digit() {
            i += 1;
            while i < c.len() && c[i].is_ascii_digit() {
                i += 1;
            }
            out.push('#');
        } else {
            out.extend(&c[start..i]);
        }
    }
    out
}

/// `clash_item` columns that matter to the user; the rest is recomputed by a check run.
const CLASH_COLS: [&str; 7] = ["test", "ka", "ia", "kb", "ib", "status", "comment"];

fn compared(table: &str, col: &str) -> bool {
    table != "clash_item" || CLASH_COLS.contains(&col)
}

fn table_names(db: &Connection, schema: &str) -> Result<Vec<String>, Error> {
    let mut st = db.prepare(&format!(
        "SELECT name FROM {schema}.sqlite_master WHERE type='table'"
    ))?;
    let v = st
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(v)
}

fn is_element(t: &str) -> bool {
    crate::phases::PHASED.iter().any(|p| *p == t)
}

fn diff_attached(
    db: &Connection,
    touched: &Changes,
    mut out: Out<'_>,
) -> Result<(ModelDiff, DiffScan), Error> {
    let names: BTreeSet<String> = table_names(db, "main")?
        .into_iter()
        .chain(table_names(db, ALIAS)?)
        .filter(|t| !skipped(t) && (t.as_str() == "meta" || touched.touched(t)))
        .collect();
    let mut order: Vec<String> = names.into_iter().collect();
    // a truncated diff keeps the elements themselves, not the rows recalculated around them
    order.sort_by_key(|t| !is_element(t));
    for t in &order {
        let tab = Table::read(db, t)?;
        let more = if tab.alias.is_some() {
            diff_by_rowid(db, &tab, &mut out)?
        } else {
            diff_by_key(db, &tab, &mut out)?
        };
        if !more {
            break;
        }
    }
    let scan = DiffScan { total: out.seen, digest: out.digest };
    if let Some(f) = out.page.as_mut() {
        f(ModelDiff { rows: std::mem::take(&mut out.rows), truncated: false });
    }
    Ok((ModelDiff { rows: out.rows, truncated: out.truncated }, scan))
}

/// Every row of a scanned diff: how many, and a digest that does not depend on their order
/// or on the rowid of a keyed row (which an undo may renumber).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiffScan {
    pub total: usize,
    pub digest: u64,
}

struct Out<'a> {
    rows: Vec<RowDiff>,
    /// Hears each full page and the last one: the diff is read once, a page at a time.
    page: Option<&'a mut dyn FnMut(ModelDiff)>,
    skip: usize,
    limit: usize,
    truncated: bool,
    /// Go on past the page, counting and hashing.
    all: bool,
    seen: usize,
    digest: u64,
}

impl<'a> Out<'a> {
    fn new(skip: usize, limit: usize, all: bool) -> Out<'a> {
        Out { rows: vec![], page: None, skip, limit, truncated: false, all, seen: 0, digest: 0 }
    }

    /// `false` means the limit is exhausted and the row was not added.
    fn push(&mut self, r: RowDiff, keyed: bool) -> bool {
        let at = self.seen;
        self.seen += 1;
        if self.all {
            self.digest = self.digest.wrapping_add(row_hash(&r, keyed));
        }
        if at < self.skip {
            return true;
        }
        if self.rows.len() >= self.limit {
            self.truncated = true;
            if let Some(f) = self.page.as_mut() {
                f(ModelDiff { rows: std::mem::take(&mut self.rows), truncated: true });
            } else if self.all {
                return true;
            } else {
                self.seen -= 1;
                return false;
            }
        }
        self.rows.push(r);
        true
    }
}

/// A clip kept in a row (a group's definition) names the model it was cut from, and the draft's
/// copy is another model than the live one (a file, not memory): that name is not a difference.
/// The one place a model name is masked: the clip a group definition keeps. Any other table or
/// column holding a `project` value is compared as it is.
pub fn unname_cell<'a>(table: &str, col: &str, v: &'a str) -> std::borrow::Cow<'a, str> {
    if table == "el_group" && col == "def" {
        std::borrow::Cow::Owned(unname_model(v))
    } else {
        std::borrow::Cow::Borrowed(v)
    }
}

fn unname_model(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    // `project` then its quoted value, quotes plain or escaped; the value runs to the next quote
    while let Some(i) = rest.find("project") {
        let head = &rest[..i + 7];
        let tail = &rest[i + 7..];
        let q = tail
            .strip_prefix("\\\"")
            .map(|t| ("\\\"", t))
            .or_else(|| tail.strip_prefix('"').map(|t| ("\"", t)));
        let open = q.and_then(|(qs, t)| {
            let t = t.strip_prefix(':')?;
            let t = t.strip_prefix(qs)?;
            Some((qs, t))
        });
        let Some((qs, val)) = open else {
            out.push_str(head);
            rest = tail;
            continue;
        };
        let Some(end) = val.find(qs) else {
            out.push_str(head);
            rest = tail;
            continue;
        };
        out.push_str(head);
        out.push_str(&tail[..tail.len() - val.len()]);
        out.push('*');
        rest = &val[end..];
    }
    out.push_str(rest);
    out
}

fn row_hash(r: &RowDiff, keyed: bool) -> u64 {
    let kind: &[u8] = match r.kind {
        RowKind::Created => b"c",
        RowKind::Changed => b"u",
        RowKind::Deleted => b"d",
    };
    let mut h = fnv1a_more(fnv1a(r.table.as_bytes()), kind);
    if !keyed {
        h = fnv1a_more(h, &r.rowid.to_le_bytes());
    }
    for c in &r.cells {
        h = fnv1a_more(h, c.col.as_bytes());
        for v in [&c.before, &c.after] {
            let v = v.as_deref().map(|x| unname_cell(&r.table, &c.col, x));
            h = fnv1a_more(h, v.as_deref().map_or([0u8, 78].as_slice(), str::as_bytes));
            h = fnv1a_more(h, &[31u8]);
        }
    }
    h
}

enum Owner {
    None,
    Own,
    KindRef(usize, usize),
    /// The host element of an outline row; none for a host that is no element.
    Host(usize, usize),
    Parent(usize, &'static str),
}

/// Table columns in both databases and how a row is identified.
struct Table {
    name: String,
    cols: Vec<String>,
    /// The rowid-alias column: the row is identified by it.
    alias: Option<usize>,
    /// Otherwise the primary-key columns; with no key, the whole row.
    key: Vec<usize>,
    owner: Owner,
    after_sql: String,
    before_sql: String,
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Name, type, position in the primary key, default value (SQL text).
type ColInfo = (String, String, i64, Option<String>);

fn columns(db: &Connection, schema: &str, t: &str) -> Result<Vec<ColInfo>, Error> {
    let mut st = db
        .prepare("SELECT name, type, pk, dflt_value FROM pragma_table_info(?1, ?2) ORDER BY cid")?;
    let v = st
        .query_map([t, schema], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<Vec<ColInfo>, _>>()?;
    Ok(v)
}

impl Table {
    fn read(db: &Connection, name: &str) -> Result<Self, Error> {
        let main = columns(db, "main", name)?;
        let base = columns(db, ALIAS, name)?;
        let (has_main, has_base) = (!main.is_empty(), !base.is_empty());
        let (primary, other, schema) = if has_main {
            (&main, &base, "main")
        } else {
            (&base, &main, ALIAS)
        };
        let info: Vec<&ColInfo> = primary
            .iter()
            .chain(other.iter().filter(|o| !primary.iter().any(|c| c.0 == o.0)))
            .filter(|c| compared(name, &c.0))
            .collect();
        let no_rowid = db
            .query_row(
                "SELECT wr FROM pragma_table_list WHERE schema=?1 AND name=?2",
                [schema, name],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
            != 0;
        let mut pk: Vec<(i64, usize)> = info
            .iter()
            .enumerate()
            .filter(|(_, c)| c.2 > 0)
            .map(|(i, c)| (c.2, i))
            .collect();
        pk.sort_unstable();
        let key: Vec<usize> = pk.into_iter().map(|p| p.1).collect();
        let alias = match key.as_slice() {
            [i] if !no_rowid && info[*i].1.eq_ignore_ascii_case("INTEGER") => Some(*i),
            _ => None,
        };
        let cols: Vec<String> = info.iter().map(|c| c.0.clone()).collect();
        // a column of one side (late ALTER): the other side reads what ALTER gives old rows
        let list = |side: &[ColInfo]| {
            info.iter()
                .map(|c| match (side.iter().any(|x| x.0 == c.0), &c.3) {
                    (true, _) => quote(&c.0),
                    (false, Some(d)) => format!("({d}) AS {}", quote(&c.0)),
                    (false, None) => format!("NULL AS {}", quote(&c.0)),
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        let rid = if no_rowid { "0" } else { "rowid" };
        let only = if name == "meta" {
            format!(" WHERE key NOT IN ('schema_version','project_uid',{FILE_KEYS})")
        } else {
            String::new()
        };
        let sel = |s: &str, l: String| format!("SELECT {rid},{l} FROM {s}.{}{only}", quote(name));
        let empty = format!("SELECT 0{} WHERE 0", ",NULL".repeat(cols.len()));
        let (m, b) = (sel("main", list(&main)), sel(ALIAS, list(&base)));
        let (after_sql, before_sql) = match (has_main, has_base) {
            (true, true) => (
                format!("{m} EXCEPT {b} ORDER BY 1"),
                format!("{b} EXCEPT {m} ORDER BY 1"),
            ),
            (true, false) => (format!("{m} ORDER BY 1"), empty),
            _ => (empty, format!("{b} ORDER BY 1")),
        };
        let owner = owner_rule(name, &cols, alias.is_some());
        Ok(Self {
            name: name.to_string(),
            cols,
            alias,
            key,
            owner,
            after_sql,
            before_sql,
        })
    }

    fn row(
        &self,
        rowid: i64,
        kind: RowKind,
        before: Option<&[Value]>,
        after: Option<&[Value]>,
    ) -> Option<RowDiff> {
        let mut cells = vec![];
        for (i, col) in self.cols.iter().enumerate() {
            if Some(i) == self.alias {
                continue;
            }
            let (b, a) = (before.map(|v| &v[i]), after.map(|v| &v[i]));
            if let (Some(x), Some(y)) = (b, a) {
                if same(x, y) {
                    continue;
                }
            }
            let (mut bt, mut at) = (b.and_then(cell_text), a.and_then(cell_text));
            if let (Some(Value::Blob(x)), Some(Value::Blob(y))) = (b, a) {
                if x.len() == y.len() {
                    bt = Some(format!("blob({}) {:016x}", x.len(), fnv1a(x)));
                    at = Some(format!("blob({}) {:016x}", y.len(), fnv1a(y)));
                }
            }
            if bt.is_some() || at.is_some() {
                cells.push(CellDiff {
                    col: col.clone(),
                    before: bt,
                    after: at,
                });
            }
        }
        if kind == RowKind::Changed && cells.is_empty() {
            return None;
        }
        let values = after.or(before).unwrap_or(&[]);
        if self.name == "meta" && kind == RowKind::Changed {
            // `value` says nothing: a setting is known by its key
            if let Some(Value::Text(k)) = self.key.first().and_then(|i| values.get(*i)) {
                for c in &mut cells {
                    c.col = k.clone();
                }
            }
        }
        Some(RowDiff {
            table: self.name.clone(),
            rowid,
            kind,
            owner: self.owner_of(rowid, values),
            cells,
        })
    }

    fn owner_of(&self, rowid: i64, v: &[Value]) -> Option<ElKey> {
        match self.owner {
            Owner::None => None,
            Owner::Own => Some((self.name.clone(), rowid)),
            Owner::KindRef(k, r) => match (v.get(k)?, v.get(r)?) {
                (Value::Text(kind), Value::Integer(id)) => Some((kind.clone(), *id)),
                _ => None,
            },
            Owner::Host(k, r) => match (v.get(k)?, v.get(r)?) {
                (Value::Text(kind), Value::Integer(id)) if is_element(kind) => Some((kind.clone(), *id)),
                _ => None,
            },
            Owner::Parent(c, parent) => match v.get(c)? {
                Value::Integer(id) => Some((parent.to_string(), *id)),
                _ => None,
            },
        }
    }
}

/// Pair kind/ref, then the element itself, then a part of its owner, then a row with its own id, then the table's first reference.
fn owner_rule(table: &str, cols: &[String], has_alias: bool) -> Owner {
    let at = |name: &str| cols.iter().position(|c| c == name);
    if table == "clash_item" {
        if let (Some(k), Some(r)) = (at("ka"), at("ia")) {
            return Owner::KindRef(k, r);
        }
    }
    if matches!(table, "prop" | "pparam_val" | "elem_phase") {
        if let (Some(k), Some(r)) = (at("kind"), at("ref")) {
            return Owner::KindRef(k, r);
        }
    }
    // an undo brings these rows back under another rowid: only the host names them
    if matches!(table, "sketch" | "boundary_link" | "boundary_link_auto") {
        if let (Some(k), Some(r)) = (at("host_kind"), at("host")) {
            return Owner::Host(k, r);
        }
    }
    if is_element(table) {
        return Owner::Own;
    }
    let parent = crate::integrity::parent_ref(table);
    if let Some((col, to, true)) = parent {
        if let Some(c) = at(col) {
            return Owner::Parent(c, to);
        }
    }
    if has_alias {
        return Owner::Own;
    }
    match parent {
        Some((col, to, _)) => at(col).map_or(Owner::None, |c| Owner::Parent(c, to)),
        None => Owner::None,
    }
}

/// Comparison as in EXCEPT: 1 and 1.0 are equal, 2^53+1 and 2^53.0 are not.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Integer(x), Value::Real(y)) | (Value::Real(y), Value::Integer(x)) => {
            const TWO63: f64 = 9_223_372_036_854_775_808.0;
            y.fract() == 0.0 && (-TWO63..TWO63).contains(y) && *y as i64 == *x
        }
        _ => a == b,
    }
}

fn cell_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Integer(i) => Some(i.to_string()),
        Value::Real(f) => Some(f.to_string()),
        Value::Text(s) => Some(s.clone()),
        Value::Blob(b) => Some(format!("blob({})", b.len())),
    }
}

type Row = (i64, Vec<Value>);

fn next_row(rows: &mut rusqlite::Rows<'_>, n: usize) -> Result<Option<Row>, Error> {
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    let id: i64 = r.get(0)?;
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        v.push(r.get::<_, Value>(i + 1)?);
    }
    Ok(Some((id, v)))
}

/// Both sides of EXCEPT are ordered by rowid: a merge without storing rows, stopping at the limit.
/// `Ok(false)` means the limit is exhausted.
fn diff_by_rowid(db: &Connection, tab: &Table, out: &mut Out) -> Result<bool, Error> {
    let n = tab.cols.len();
    let mut after_st = db.prepare(&tab.after_sql)?;
    let mut before_st = db.prepare(&tab.before_sql)?;
    let mut after = after_st.query([])?;
    let mut before = before_st.query([])?;
    let mut a = next_row(&mut after, n)?;
    let mut b = next_row(&mut before, n)?;
    loop {
        let row = match (a.take(), b.take()) {
            (None, None) => return Ok(true),
            (Some(x), None) => {
                a = next_row(&mut after, n)?;
                tab.row(x.0, RowKind::Created, None, Some(x.1.as_slice()))
            }
            (None, Some(y)) => {
                b = next_row(&mut before, n)?;
                tab.row(y.0, RowKind::Deleted, Some(y.1.as_slice()), None)
            }
            (Some(x), Some(y)) => match x.0.cmp(&y.0) {
                Ordering::Less => {
                    b = Some(y);
                    a = next_row(&mut after, n)?;
                    tab.row(x.0, RowKind::Created, None, Some(x.1.as_slice()))
                }
                Ordering::Greater => {
                    a = Some(x);
                    b = next_row(&mut before, n)?;
                    tab.row(y.0, RowKind::Deleted, Some(y.1.as_slice()), None)
                }
                Ordering::Equal => {
                    a = next_row(&mut after, n)?;
                    b = next_row(&mut before, n)?;
                    tab.row(
                        x.0,
                        RowKind::Changed,
                        Some(y.1.as_slice()),
                        Some(x.1.as_slice()),
                    )
                }
            },
        };
        if let Some(r) = row {
            if !out.push(r, false) {
                return Ok(false);
            }
        }
    }
}

fn read_all(db: &Connection, sql: &str, n: usize) -> Result<Vec<Row>, Error> {
    let mut st = db.prepare(sql)?;
    let mut rows = st.query([])?;
    let mut v = vec![];
    while let Some(r) = next_row(&mut rows, n)? {
        v.push(r);
    }
    Ok(v)
}

fn key_text(key: &[usize], v: &[Value]) -> String {
    let mut s = String::new();
    if key.is_empty() {
        for c in v {
            s += &format!("{c:?}\u{1f}");
        }
    } else {
        for &i in key {
            s += &format!("{:?}\u{1f}", v[i]);
        }
    }
    s
}

/// Tables without a rowid alias: rowid is unstable (undo re-inserts the row), so the pair
/// is looked up by key, and a row with the same content but a new rowid is not a difference.
fn diff_by_key(db: &Connection, tab: &Table, out: &mut Out) -> Result<bool, Error> {
    let n = tab.cols.len();
    let after = read_all(db, &tab.after_sql, n)?;
    let mut old: HashMap<String, Vec<Row>> = HashMap::new();
    for r in read_all(db, &tab.before_sql, n)? {
        old.entry(key_text(&tab.key, &r.1)).or_default().push(r);
    }
    let mut rows = vec![];
    for (id, v) in &after {
        let pair = old.get_mut(&key_text(&tab.key, v)).and_then(Vec::pop);
        rows.extend(match pair {
            Some((_, was)) => tab.row(
                *id,
                RowKind::Changed,
                Some(was.as_slice()),
                Some(v.as_slice()),
            ),
            None => tab.row(*id, RowKind::Created, None, Some(v.as_slice())),
        });
    }
    for (id, was) in old.values().flatten() {
        rows.extend(tab.row(*id, RowKind::Deleted, Some(was.as_slice()), None));
    }
    rows.sort_by_key(|r| r.rowid);
    for r in rows {
        if !out.push(r, true) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
#[path = "ai_plan_tests.rs"]
mod tests;
