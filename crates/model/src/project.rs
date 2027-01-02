// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Native project file `.ddc` (SQLite). The user's file is never edited in place:
//! open copies it to a private working file, save writes a temp file beside the target through
//! the online backup API, fsyncs and renames it over, so a failure or a full disk leaves the old
//! file whole. A lock file beside the project keeps two instances from saving over each other.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use web_time::{Duration, Instant};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};

use crate::{file, schema, Error, Model};

/// Extension of a project file.
pub const PROJECT_EXT: &str = "ddc";

const STEP_PAGES: i32 = 2048;
/// Steps a busy source may wait, 20 ms each.
const BUSY_STEPS: u32 = 1500;
/// How long a rename waits for a scanner or a reader to let go of the old file (Windows).
pub const RENAME_WAIT: Duration = Duration::from_secs(30);

/// Why a project file did not open or save; the UI turns each into a plain message.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("{} is open in another window or program. Close it there or choose another file name, then try again.", .0.display())]
    Locked(PathBuf),
    #[error("file schema version {found} is newer than supported {supported}")]
    Newer { found: i64, supported: i64 },
    #[error("file is damaged: {0}")]
    Damaged(String),
    #[error("not a project file: {}", .0.display())]
    NotProject(PathBuf),
    #[error(transparent)]
    Model(Error),
}

impl From<Error> for ProjectError {
    fn from(e: Error) -> Self {
        match e {
            Error::NewerVersion { found, supported } => Self::Newer { found, supported },
            Error::Corrupt(s) => Self::Damaged(s),
            Error::Db(rusqlite::Error::SqliteFailure(f, m))
                if matches!(
                    f.code,
                    rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
                ) =>
            {
                Self::Damaged(m.unwrap_or_else(|| f.to_string()))
            }
            e => Self::Model(e),
        }
    }
}

impl From<rusqlite::Error> for ProjectError {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e).into()
    }
}

impl From<std::io::Error> for ProjectError {
    fn from(e: std::io::Error) -> Self {
        Self::Model(Error::Io(e))
    }
}

fn side(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Removes a private database file with its log files and migration copies (never a user's file).
pub fn remove_db_files(p: &Path) {
    for s in ["", "-wal", "-shm", "-journal", ".drafts"] {
        let _ = fs::remove_file(side(p, s));
    }
    let (Some(dir), Some(name)) = (p.parent(), p.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let pre = format!("{name}.bak-v");
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&pre) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Copies `src` page by page into a new file `tmp`; `on_step(done, total)` may stop it with an
/// error. The result is one portable file with no log beside it.
fn backup_into(
    src: &Connection,
    tmp: &Path,
    check: bool,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut out = Connection::open(tmp)?;
    {
        let b = Backup::new(src, &mut out)?;
        let mut waited = 0;
        loop {
            let r = b.step(STEP_PAGES)?;
            let p = b.progress();
            let total = p.pagecount.max(0) as u64;
            on_step(total.saturating_sub(p.remaining.max(0) as u64), total)?;
            match r {
                StepResult::Done => break,
                StepResult::More => waited = 0,
                _ => {
                    waited += 1;
                    if waited > BUSY_STEPS {
                        return Err(Error::Invalid("database stays busy".into()));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
    out.execute_batch("PRAGMA journal_mode=DELETE;")?;
    if check {
        file::quick(&out)?;
    }
    out.close().map_err(|(_, e)| Error::Db(e))?;
    fs::OpenOptions::new().write(true).open(tmp)?.sync_all()?;
    Ok(())
}

/// Copy of `src`, which is only read, into the private file `work`; its content is not checked.
pub(crate) fn private_copy(
    src: &Path,
    work: &Path,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    let db = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    backup_into(&db, work, false, on_step)
}

/// A log left beside the target would replay over the new file: merge a `-wal` into the old file
/// or roll its `-journal` back first. Failing here stops the save with the old file intact.
fn settle_log(dst: &Path) -> Result<(), Error> {
    if !side(dst, "-wal").exists() && !side(dst, "-journal").exists() {
        return Ok(());
    }
    let db = Connection::open(dst)?;
    db.busy_timeout(Duration::from_secs(2))?;
    // the read is what rolls a journal back
    db.execute_batch("PRAGMA journal_mode=DELETE; SELECT count(*) FROM sqlite_master;")?;
    db.close().map_err(|(_, e)| Error::Db(e))?;
    if side(dst, "-wal").exists() {
        return Err(Error::Invalid(format!("{} is in use", dst.display())));
    }
    Ok(())
}

/// Rename that is on the disk when it returns: «Saved» survives a power cut right after it.
#[cfg(windows)]
fn rename_over(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 1;
    const MOVEFILE_WRITE_THROUGH: u32 = 8;
    const PATH_NOT_FOUND: i32 = 3;
    const NAME_TOO_LONG: i32 = 206;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain(Some(0)).collect() };
    let (from, to) = (wide(tmp), wide(dst));
    let flags = MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH;
    // SAFETY: both are NUL-terminated wide strings that outlive the call
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } != 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        // over the plain path limit: std knows the long form
        Some(PATH_NOT_FOUND | NAME_TOO_LONG) => fs::rename(tmp, dst),
        _ => Err(e),
    }
}

#[cfg(not(windows))]
fn rename_over(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    fs::rename(tmp, dst)?;
    if let Some(dir) = dst.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// A scanner or a reader may let go of `dst` soon. Not so for a folder or a read-only file.
fn may_clear(e: &std::io::Error, dst: &Path) -> bool {
    cfg!(windows)
        && matches!(e.raw_os_error(), Some(5 | 32 | 33 | 1224))
        && fs::metadata(dst).map_or(true, |m| !m.is_dir() && !m.permissions().readonly())
}

/// What an earlier crash left beside `dst`. The caller holds the lock on `dst`, so no live
/// instance writes these; backups have their own prefix.
fn remove_stale_temps(dst: &Path) {
    let Some(name) = dst.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let dir = dst.parent().filter(|d| !d.as_os_str().is_empty());
    let pre = format!("{name}.tmp-");
    for e in fs::read_dir(dir.unwrap_or(Path::new(".")))
        .into_iter()
        .flatten()
        .flatten()
    {
        if e.file_name().to_string_lossy().starts_with(&pre) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Atomic replace of `dst` by `tmp` in the same folder, durable on return, with no database log
/// step: for any file. A file held by a scanner or a reader is retried for `wait`; `on_step` may
/// stop the wait with an error. On failure both files are as they were.
pub fn replace_file(
    tmp: &Path,
    dst: &Path,
    wait: Duration,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    replace_guarded(tmp, dst, wait, on_step, &mut |_, _| Ok(()))
}

/// Asked with (new file, file to be replaced) right before every try to rename: an error stops
/// the save with both files as they were.
pub type RenameGuard<'a> = dyn FnMut(&Path, &Path) -> Result<(), Error> + 'a;

fn replace_guarded(
    tmp: &Path,
    dst: &Path,
    wait: Duration,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
    guard: &mut RenameGuard,
) -> Result<(), Error> {
    // outside Windows a rename goes over a read-only file: the person's protection stands
    if cfg!(unix) && fs::metadata(dst).is_ok_and(|m| m.permissions().readonly()) {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into());
    }
    let started = Instant::now();
    let mut pause = Duration::from_millis(50);
    loop {
        guard(tmp, dst)?;
        match rename_over(tmp, dst) {
            Ok(()) => return Ok(()),
            Err(e) if may_clear(&e, dst) && started.elapsed() < wait => {
                // Cancel stops the wait
                on_step(1, 1)?;
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(1));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// A copy is asked for on the UI thread: a held target is reported instead of waited out.
const COPY_WAIT: Duration = Duration::from_secs(2);

fn replace(
    tmp: &Path,
    dst: &Path,
    wait: Duration,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
    guard: &mut RenameGuard,
) -> Result<(), Error> {
    settle_log(dst)?;
    cut("settled");
    replace_guarded(tmp, dst, wait, on_step, guard)?;
    cut("renamed");
    remove_stale_temps(dst);
    Ok(())
}

#[cfg(test)]
thread_local!(static CUT: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") });

/// Test seam: the program dies at the named step of a save on this thread, nothing is cleaned up.
fn cut(_step: &str) {
    #[cfg(test)]
    if CUT.get() == _step {
        panic!("cut at {_step}");
    }
}

pub(crate) fn safe_write(
    src: &Connection,
    dst: &Path,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    safe_write_guarded(src, dst, on_step, &mut |_, _| Ok(()))
}

fn safe_write_guarded(
    src: &Connection,
    dst: &Path,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
    guard: &mut RenameGuard,
) -> Result<(), Error> {
    let tmp = file::tmp_path(dst);
    let mut res = backup_into(src, &tmp, true, &mut *on_step);
    if res.is_ok() {
        cut("copied");
        res = file::stamp_checksum(&tmp);
    }
    if res.is_ok() {
        cut("stamped");
        res = replace(&tmp, dst, RENAME_WAIT, on_step, guard);
    }
    if res.is_err() {
        remove_db_files(&tmp);
    }
    res
}

/// Safe save from a working file on its own connection: runs on any thread while the editor
/// keeps writing. The read transaction pins one consistent state for the whole copy.
pub fn save_project_file(
    work: &Path,
    dst: &Path,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    save_project_file_guarded(work, dst, on_step, &mut |_, _| Ok(()))
}

/// [`save_project_file`] that asks `guard` right before the old file is replaced.
pub fn save_project_file_guarded(
    work: &Path,
    dst: &Path,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
    guard: &mut RenameGuard,
) -> Result<(), Error> {
    fs::metadata(work)?;
    let src = Connection::open(work)?;
    src.busy_timeout(Duration::from_secs(5))?;
    src.execute_batch("BEGIN; SELECT count(*) FROM sqlite_master;")?;
    let res = safe_write_guarded(&src, dst, on_step, guard);
    let _ = src.execute_batch("COMMIT;");
    res
}

/// Snapshot `<file>.snap-<ms>` of a working file on its own connection, for a worker thread.
pub fn autosave_file(work: &Path, file_name: &Path, keep: usize) -> Result<PathBuf, Error> {
    fs::metadata(work)?;
    let db = Connection::open(work)?;
    db.busy_timeout(Duration::from_secs(5))?;
    file::autosave_db(&db, file_name, keep)
}

/// Format version of a project file; refuses newer files and files that are not projects.
/// `min_reader` is not asked: edits that write a row anew (`INSERT OR REPLACE`) would empty the
/// columns this build does not know.
pub fn probe_project(path: &Path) -> Result<i64, ProjectError> {
    fs::metadata(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let found = schema::detect(&db)?;
    if found > schema::VERSION {
        return Err(ProjectError::Newer {
            found,
            supported: schema::VERSION,
        });
    }
    if found <= 0 {
        return Err(ProjectError::NotProject(path.to_path_buf()));
    }
    Ok(found)
}

/// Result of [`open_project_copy`].
pub struct OpenedCopy {
    pub model: Model,
    /// The file had this older format; the working copy is upgraded, the file itself is not.
    pub upgraded_from: Option<i64>,
    /// Copy of the older file, written because the first save will replace it.
    pub backup: Option<PathBuf>,
}

/// Opens project `src` on a new working file `work`. `src` is only read; an older format is
/// upgraded on the copy, and with `keep_backup` a `<src>.bak-v<old>` is written first.
pub fn open_project_copy(
    src: &Path,
    work: &Path,
    keep_backup: bool,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
) -> Result<OpenedCopy, ProjectError> {
    let found = probe_project(src)?;
    let old = found < schema::VERSION;
    let db = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut backup = None;
    if old && keep_backup {
        backup = Some(file::project_backup(&db, src, found)?);
    }
    // Model::open below runs the integrity check on the copy
    backup_into(&db, work, false, on_step)?;
    drop(db);
    // a recovery copy opened as a project
    file::drop_drafts(work)?;
    let w = work
        .to_str()
        .ok_or_else(|| Error::Invalid("non-UTF-8 path".into()))?;
    // the user's file is the real one: a second copy of the private file would only be deleted
    let model = {
        let _private = schema::PrivateCopy::enter();
        Model::open_working(w)?
    };
    Ok(OpenedCopy {
        model,
        upgraded_from: old.then_some(found),
        backup,
    })
}

impl Model {
    /// A private working file: losing it in a power cut costs only what autosave covers, so
    /// commits do not wait for the disk.
    pub fn open_working(path: &str) -> Result<Model, Error> {
        let m = Model::open_ours(path)?;
        // a session that dies leaves only this file: marked as ours it opens again whatever it
        // holds. On its own connection, so the change counter of the model does not move.
        // An older version's stamp is rewritten too, or every autosave would copy twice.
        if cfg!(not(target_arch = "wasm32")) {
            let _ = Connection::open(path).map(|db| crate::finite::stamp_writer(&db));
        }
        m.db.execute_batch("PRAGMA synchronous=NORMAL;")?;
        Ok(m)
    }

    /// Safe save on this connection (a model kept in memory has no second one).
    pub fn save_project_to(
        &self,
        dst: &Path,
        on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.save_project_guarded(dst, on_step, &mut |_, _| Ok(()))
    }

    /// [`Model::save_project_to`] that asks `guard` right before the old file is replaced.
    pub fn save_project_guarded(
        &self,
        dst: &Path,
        on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
        guard: &mut RenameGuard,
    ) -> Result<(), Error> {
        if cfg!(target_arch = "wasm32") {
            return Ok(crate::fs::write(dst, self.to_file_bytes()?)?);
        }
        safe_write_guarded(&self.db, dst, on_step, guard)
    }

    /// Copy of the project for another person. Cloud consent is per project and per person, so
    /// the grants (`egress.*` except the local-only switch, `mcp.*`) never travel; the AI journal
    /// is left out unless `keep_journal`. The strip happens on the temporary file, so no
    /// unstripped copy ever has the final name. This model is not changed.
    pub fn save_shared_copy(
        &self,
        dst: &Path,
        keep_journal: bool,
        on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let tmp = file::tmp_path(dst);
        let mut res = backup_into(&self.db, &tmp, true, &mut *on_step)
            .and_then(|_| crate::ai_audit::strip_for_copy(&tmp, keep_journal))
            .and_then(|_| crate::finite::stamp_writer(&Connection::open(&tmp)?).map(drop))
            // the source may hold changes, or an upgrade, newer than its stored checksum
            .and_then(|_| file::stamp_checksum(&tmp));
        // in the page SQLite keeps its files apart from the page's store: the bytes cross over
        #[cfg(target_arch = "wasm32")]
        {
            res = res.and_then(|_| {
                let mut db = Connection::open(&tmp)?;
                Ok(crate::fs::write(&tmp, &*db.serialize(rusqlite::MAIN_DB)?)?)
            });
            rusqlite::ffi::MemVfsUtil::<rusqlite::ffi::WasmOsCallback>::new().delete_db(&tmp.to_string_lossy());
            if res.is_ok() {
                return Ok(crate::fs::rename(&tmp, dst)?);
            }
        }
        if res.is_ok() {
            res = replace(&tmp, dst, COPY_WAIT, on_step, &mut |_, _| Ok(()));
        }
        if res.is_err() {
            remove_db_files(&tmp);
        }
        res
    }
}

/// Lock taken by another live instance, or the folder refuses a lock file.
#[derive(Debug)]
pub enum LockError {
    Busy,
    Io(std::io::Error),
}

/// Who holds a lock, from its side file `<target>.lock.host`: process, computer, one-time mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockHolder {
    pub pid: String,
    pub host: String,
    /// The person there, as they chose to be named; empty when they did not.
    pub user: String,
    token: String,
}

impl LockHolder {
    /// Person and computer as a message names them.
    pub fn who(&self) -> String {
        if self.user.is_empty() {
            self.host.clone()
        } else {
            format!("{}, {}", self.user, self.host)
        }
    }
}

/// Lock on `<target>.lock`, held while this value lives. The system releases it when the process
/// dies, so a crash leaves no stale lock on this computer. A lock another computer left on a
/// shared folder goes only by [`ProjectLock::take_over`].
#[derive(Debug)]
pub struct ProjectLock {
    file: Option<File>,
    path: PathBuf,
    /// Mark in the `.host` file; `None`: a lock without a computer name.
    token: Option<String>,
    /// The person's name in the `.host` file; empty: none.
    person: String,
}

impl ProjectLock {
    /// Process of this computer that holds the lock of `target` right now, from its side file;
    /// `None` when it is free, held on another computer, or the file is unreadable. The files a
    /// killed process left behind say nothing: when the lock can be taken the owner is gone, the
    /// files are removed and nobody holds it.
    pub fn holder_pid(target: &Path) -> Option<u32> {
        let (lock, pid) = (side(target, ".lock"), side(target, ".lock.pid"));
        if lock.exists() || pid.exists() {
            if let Ok(f) = take_lock(&lock, true) {
                let _ = fs::remove_file(side(&lock, ".host"));
                let _ = fs::remove_file(&pid);
                drop(f);
                let _ = fs::remove_file(&lock);
                return None;
            }
        }
        if foreign_holder(&lock).is_some() {
            return None;
        }
        fs::read_to_string(pid).ok()?.trim().parse().ok()
    }

    /// The other computer whose lock made [`ProjectLock::acquire`] answer `Busy`.
    pub fn other_computer(target: &Path) -> Option<LockHolder> {
        foreign_holder(&side(target, ".lock"))
    }

    /// False when the system knows the other computer still holds the file open.
    pub fn may_take_over(target: &Path) -> bool {
        cfg!(not(windows)) || File::open(side(target, ".lock")).is_ok()
    }

    pub fn acquire(target: &Path) -> Result<Self, LockError> {
        Self::take(target, true)
    }

    /// Lock on a file only this computer uses (working files, session marks): carries no computer
    /// name, so renaming the computer never strands it.
    pub fn acquire_local(target: &Path) -> Result<Self, LockError> {
        Self::take(target, false)
    }

    fn take(target: &Path, shared: bool) -> Result<Self, LockError> {
        let path = side(target, ".lock");
        let file = take_lock(&path, shared)?;
        // the lock file itself cannot be read by others while it is held: the owner is told apart
        // by a second small file, for "switch to that window"
        let _ = fs::write(side(target, ".lock.pid"), crate::process_id().to_string());
        // older programs read the pid files whole, so the computer has a file of its own
        let token = host_name().filter(|_| shared).and_then(|host| {
            let token = new_token();
            let text = host_text(host, &token, "");
            fs::write(side(&path, ".host"), text).ok().map(|()| token)
        });
        Ok(Self {
            file: Some(file),
            path,
            token,
            person: String::new(),
        })
    }

    /// Writes the person's name beside the computer's, or takes it out when `name` is empty. A
    /// new lock never holds one. False when the file could not be written or is not ours now.
    pub fn name_person(&mut self, name: &str) -> bool {
        let name = clean_host(name);
        let (Some(token), Some(host)) = (self.token.as_ref(), host_name()) else {
            return true;
        };
        if name == self.person {
            return true;
        }
        if !self.is_ours() {
            return false;
        }
        // whole or not at all: others read it at any time
        let (to, tmp) = (side(&self.path, ".host"), side(&self.path, ".host.tmp"));
        let done = fs::write(&tmp, host_text(host, token, &name)).and_then(|()| fs::rename(&tmp, &to));
        if done.is_err() {
            let _ = fs::remove_file(&tmp);
            return false;
        }
        self.person = name;
        true
    }

    /// Removes the lock the person was shown as `shown` and takes it. `Busy` when somebody else
    /// holds it by now or the other computer still has the file open.
    pub fn take_over(target: &Path, shown: &LockHolder) -> Result<Self, LockError> {
        let path = side(target, ".lock");
        if read_holder(&path).as_ref() != Some(shown) {
            // released meanwhile, or taken by another program: the usual rules
            return Self::acquire(target);
        }
        clear_lock(&path, shown)?;
        Self::acquire(target)
    }

    /// False once another computer or an older program took this lock over.
    pub fn is_ours(&self) -> bool {
        if self.token.is_none() {
            return true;
        }
        // on Windows a held lock file cannot be read: one that can has lost its handle, as after
        // a sleep or a dropped connection
        match fs::read_to_string(&self.path) {
            Ok(pid) if pid.trim() != crate::process_id().to_string() => false,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            _ => self.names_us(),
        }
    }

    /// The files beside the lock are still the ones written here.
    fn names_us(&self) -> bool {
        let Some(token) = self.token.as_ref() else {
            return true;
        };
        let pid = fs::read_to_string(side(&self.path, ".pid"));
        // an older program that took the lock wrote only its pid
        pid.map_or(true, |p| p.trim() == crate::process_id().to_string())
            && fs::read_to_string(side(&self.path, ".host"))
                .map_or(true, |t| t.lines().nth(2) == Some(token.as_str()))
    }
}

impl Drop for ProjectLock {
    fn drop(&mut self) {
        // a lock whose handle was lost is still cleared away here, unless somebody has it now
        let ours = if cfg!(windows) { self.names_us() } else { self.is_ours() };
        if !ours {
            return;
        }
        // the side files go while the lock is held: later they could be the next holder's
        if self.token.is_some() {
            let _ = fs::remove_file(side(&self.path, ".host"));
        }
        let _ = fs::remove_file(side(&self.path, ".pid"));
        self.file.take();
        let _ = fs::remove_file(&self.path);
    }
}

fn new_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let at = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{at:x}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

/// Name of this computer; `None` when the system does not tell, then locks work without it.
fn host_name() -> Option<&'static str> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    #[cfg(windows)]
    let ask = || std::env::var("COMPUTERNAME").ok();
    #[cfg(not(windows))]
    let ask = || {
        let run = |cmd: &str, args: &[&str]| {
            let out = std::process::Command::new(cmd).args(args).output().ok()?;
            let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (out.status.success() && !name.is_empty()).then_some(name)
        };
        // the network may rename the plain host name of a Mac from day to day
        cfg!(target_os = "macos")
            .then(|| run("scutil", &["--get", "LocalHostName"]))
            .flatten()
            .or_else(|| run("uname", &["-n"]))
    };
    NAME.get_or_init(|| ask().map(|n| clean_host(&n)).filter(|n| !n.is_empty()))
        .as_deref()
}

/// Content of the `.host` file; the person's line is there only with a name.
fn host_text(host: &str, token: &str, person: &str) -> String {
    let text = format!("{}\n{host}\n{token}", crate::process_id());
    if person.is_empty() {
        text
    } else {
        format!("{text}\n{person}")
    }
}

/// One short line: the name comes from a file others write and is shown in a window.
fn clean_host(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(64).collect()
}

/// The `.host` file beside `lock`, when it belongs to the lock as it is now: an older program
/// that took the lock since wrote only its pid.
fn read_holder(lock: &Path) -> Option<LockHolder> {
    let text = fs::read_to_string(side(lock, ".host")).ok()?;
    let mut lines = text.lines();
    let (pid, host, token) = (lines.next()?, clean_host(lines.next()?), lines.next()?);
    let user = clean_host(lines.next().unwrap_or_default());
    let pid_in = |p: &Path| {
        let t = fs::read_to_string(p).ok()?.trim().to_string();
        (!t.is_empty()).then_some(t)
    };
    // on Windows the lock file is empty and cannot be read while held
    let now = pid_in(lock).or_else(|| pid_in(&side(lock, ".pid")))?;
    (now == pid && !host.is_empty()).then(|| LockHolder {
        pid: pid.to_string(),
        host,
        user,
        token: token.to_string(),
    })
}

fn foreign_holder(lock: &Path) -> Option<LockHolder> {
    let me = host_name()?;
    read_holder(lock).filter(|h| !h.host.eq_ignore_ascii_case(me))
}

#[cfg(windows)]
fn open_exclusive(path: &Path, create: bool) -> Result<File, LockError> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .share_mode(0)
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(SHARING_VIOLATION | LOCK_VIOLATION) => LockError::Busy,
            _ => LockError::Io(e),
        })
}

/// A free handle does not prove that another computer is gone: a sleep or a dropped connection
/// loses it, and a computer of another kind holds none. Its name beside the lock counts.
#[cfg(windows)]
fn take_lock(path: &Path, shared: bool) -> Result<File, LockError> {
    use std::io::Read;
    let mut f = open_exclusive(path, true)?;
    let mut pid = String::new();
    let _ = f.read_to_string(&mut pid);
    let pid = pid.trim();
    // the pid inside, when there is one, tells whether the name belongs to this lock
    if shared && foreign_holder(path).is_some_and(|h| pid.is_empty() || h.pid == pid) {
        return Err(LockError::Busy);
    }
    let _ = f.set_len(0);
    Ok(f)
}

/// Removes the lock of `shown`; the exclusive handle keeps a second person out meanwhile.
#[cfg(windows)]
fn clear_lock(path: &Path, shown: &LockHolder) -> Result<(), LockError> {
    let f = match open_exclusive(path, false) {
        Err(LockError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        r => r?,
    };
    // the pid file answers for the lock, which nobody can read now
    let same = fs::read_to_string(side(path, ".host"))
        .is_ok_and(|t| t.lines().nth(2) == Some(shown.token.as_str()));
    if !same {
        return Err(LockError::Busy);
    }
    f.set_len(0).map_err(LockError::Io)?;
    let _ = fs::remove_file(side(path, ".host"));
    Ok(())
}

#[cfg(not(windows))]
fn take_lock(path: &Path, shared: bool) -> Result<File, LockError> {
    use std::io::Write;
    for _ in 0..2 {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut f) => {
                let _ = write!(f, "{}", crate::process_id());
                return Ok(f);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let busy = || {
                    (shared && foreign_holder(path).is_some())
                        || pid_alive(fs::read_to_string(path).unwrap_or_default().trim())
                };
                if busy() {
                    return Err(LockError::Busy);
                }
                // another computer may be between its lock and its name
                if shared && read_holder(path).is_none() {
                    // the page has one thread and no such files: a sleep panics there
                    #[cfg(not(target_arch = "wasm32"))]
                    std::thread::sleep(HOST_WAIT);
                    if busy() {
                        return Err(LockError::Busy);
                    }
                }
                let _ = fs::remove_file(path);
            }
            Err(e) => return Err(LockError::Io(e)),
        }
    }
    Err(LockError::Busy)
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
const HOST_WAIT: Duration = Duration::from_millis(300);

/// Removes the lock of `shown`. It is moved off first and looked at: of two people who answer at
/// once, the second finds the new lock of the first in hand and puts it back.
#[cfg(not(windows))]
fn clear_lock(path: &Path, shown: &LockHolder) -> Result<(), LockError> {
    let off = side(path, &format!(".off-{}", new_token()));
    match fs::rename(path, &off) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        r => r.map_err(LockError::Io)?,
    }
    let pid = fs::read_to_string(&off).unwrap_or_default();
    let named = fs::read_to_string(side(path, ".host"))
        .is_ok_and(|t| t.lines().nth(2) == Some(shown.token.as_str()));
    if !named || !(pid.trim().is_empty() || pid.trim() == shown.pid) {
        // many shares know no hard links; a lock that is there again by now is somebody's
        if fs::hard_link(&off, path).is_ok() || path.exists() {
            let _ = fs::remove_file(&off);
        } else {
            let _ = fs::rename(&off, path);
        }
        return Err(LockError::Busy);
    }
    let _ = fs::remove_file(side(path, ".host"));
    let _ = fs::remove_file(&off);
    Ok(())
}

#[cfg(not(windows))]
fn pid_alive(pid: &str) -> bool {
    !pid.is_empty()
        && std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-project-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn go(_: u64, _: u64) -> Result<(), Error> {
        Ok(())
    }

    fn levels(m: &Model) -> i64 {
        m.sql()
            .query_row("SELECT count(*) FROM level", [], |r| r.get(0))
            .unwrap()
    }

    fn working(p: &Path, n: usize) -> Model {
        let mut m = Model::open_working(p.to_str().unwrap()).unwrap();
        for k in 0..n {
            m.add_level(&format!("L{k}"), k as f64 * 3.0).unwrap();
        }
        m
    }

    fn no_temp(d: &Path) {
        let left: Vec<String> = fs::read_dir(d)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[cfg(windows)]
    #[test]
    fn a_copy_over_a_held_file_answers_at_once() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("held-copy");
        let dst = d.join("out.ddc");
        std::fs::write(&dst, b"theirs").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&dst).unwrap();
        let m = Model::open(":memory:").unwrap();
        let started = Instant::now();
        assert!(m.save_shared_copy(&dst, false, &mut |_, _| Ok(())).is_err());
        assert!(started.elapsed() < Duration::from_secs(15), "the window stood frozen");
        drop(held);
        assert_eq!(std::fs::read(&dst).unwrap(), b"theirs");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_read_only_target_is_not_written_over() {
        let d = dir("read-only");
        let (tmp, dst) = (d.join("new"), d.join("kept.ddc"));
        std::fs::write(&tmp, b"new").unwrap();
        std::fs::write(&dst, b"protected").unwrap();
        let mut p = std::fs::metadata(&dst).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&dst, p.clone()).unwrap();
        assert!(replace_file(&tmp, &dst, Duration::ZERO, &mut |_, _| Ok(())).is_err());
        assert_eq!(std::fs::read(&dst).unwrap(), b"protected");
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(&dst, p).unwrap();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_files_of_a_killed_process_do_not_name_a_holder() {
        let d = dir("lockpid");
        let target = d.join("p.ddc");
        let held = ProjectLock::acquire(&target).unwrap();
        assert_eq!(ProjectLock::holder_pid(&target), Some(crate::process_id()));
        // a clean exit removes both files
        drop(held);
        assert!(!side(&target, ".lock").exists() && !side(&target, ".lock.pid").exists());
        assert_eq!(ProjectLock::holder_pid(&target), None);
        // a kill leaves them behind with a pid that may belong to another program by now
        fs::write(side(&target, ".lock"), "").unwrap();
        fs::write(side(&target, ".lock.pid"), "999999").unwrap();
        assert_eq!(ProjectLock::holder_pid(&target), None);
        assert!(!side(&target, ".lock").exists() && !side(&target, ".lock.pid").exists());
        // the lock is free to take afterwards
        assert!(ProjectLock::acquire(&target).is_ok());
    }

    #[test]
    fn round_trip_gives_one_portable_file_and_never_edits_it() {
        let d = dir("rt");
        let (work, dst) = (d.join("work.ddc"), d.join("p.ddc"));
        let m = working(&work, 2);
        save_project_file(&work, &dst, &mut go).unwrap();
        assert!(!side(&dst, "-wal").exists() && !side(&dst, "-shm").exists());
        no_temp(&d);
        let bytes = fs::read(&dst).unwrap();
        let w2 = d.join("work2.ddc");
        let mut o = open_project_copy(&dst, &w2, true, &mut go).unwrap();
        assert_eq!(levels(&o.model), 2);
        assert!(o.upgraded_from.is_none() && o.backup.is_none());
        o.model.add_level("edit", 9.0).unwrap();
        assert_eq!(
            fs::read(&dst).unwrap(),
            bytes,
            "edits stay in the working file"
        );
        // a save replaces the file with the working state, journal included
        save_project_file(&w2, &dst, &mut go).unwrap();
        let w3 = d.join("work3.ddc");
        let o3 = open_project_copy(&dst, &w3, true, &mut go).unwrap();
        assert_eq!(levels(&o3.model), 3);
        drop((m, o, o3));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn memory_model_saves_on_its_own_connection() {
        let d = dir("mem");
        let dst = d.join("m.ddc");
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("A", 0.0).unwrap();
        m.save_project_to(&dst, &mut go).unwrap();
        let o = open_project_copy(&dst, &d.join("w.ddc"), true, &mut go).unwrap();
        assert_eq!(levels(&o.model), 1);
        drop(o);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn failed_save_leaves_the_old_file_intact_and_no_temp() {
        let d = dir("fail");
        let (work, dst) = (d.join("work.ddc"), d.join("p.ddc"));
        let mut m = working(&work, 1);
        save_project_file(&work, &dst, &mut go).unwrap();
        let bytes = fs::read(&dst).unwrap();
        m.add_level("later", 3.0).unwrap();
        // the disk fills up in the middle of the copy
        let mut full = |_: u64, _: u64| -> Result<(), Error> {
            Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                "no space left on device",
            )))
        };
        assert!(save_project_file(&work, &dst, &mut full).is_err());
        assert_eq!(fs::read(&dst).unwrap(), bytes);
        no_temp(&d);
        // the target cannot be replaced at all
        let occupied = d.join("folder.ddc");
        fs::create_dir_all(&occupied).unwrap();
        assert!(save_project_file(&work, &occupied, &mut go).is_err());
        assert!(occupied.is_dir());
        no_temp(&d);
        // and the model still saves afterwards
        save_project_file(&work, &dst, &mut go).unwrap();
        assert_ne!(fs::read(&dst).unwrap(), bytes);
        drop(m);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn save_copies_one_state_while_the_editor_keeps_writing() {
        let d = dir("live");
        let (work, dst) = (d.join("work.ddc"), d.join("p.ddc"));
        let m = working(&work, 3);
        let h = {
            let (work, dst) = (work.clone(), dst.clone());
            std::thread::spawn(move || {
                // slow copy, one step at a time
                let mut slow = |_: u64, _: u64| -> Result<(), Error> {
                    std::thread::sleep(Duration::from_millis(5));
                    Ok(())
                };
                save_project_file(&work, &dst, &mut slow)
            })
        };
        let mut m = m;
        for k in 0..20 {
            m.add_level(&format!("W{k}"), 100.0 + k as f64).unwrap();
        }
        h.join().unwrap().unwrap();
        let o = open_project_copy(&dst, &d.join("w2.ddc"), true, &mut go).unwrap();
        assert!(levels(&o.model) >= 3, "a whole state, never a torn one");
        drop((m, o));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_save_cut_at_any_step_leaves_a_whole_file_and_the_next_save_works() {
        for step in ["copying", "copied", "stamped", "settled", "renamed"] {
            let d = dir(&format!("cut-{step}"));
            let (work, dst) = (d.join("work.ddc"), d.join("p.ddc"));
            let mut m = working(&work, 1);
            save_project_file(&work, &dst, &mut go).unwrap();
            let old = fs::read(&dst).unwrap();
            m.add_level("new", 9.0).unwrap();
            CUT.set(step);
            let died = std::panic::catch_unwind(|| {
                save_project_file(&work, &dst, &mut |_, _| {
                    cut("copying");
                    Ok(())
                })
            });
            CUT.set("");
            assert!(died.is_err(), "{step}: the cut was reached");
            let renamed = step == "renamed";
            assert_eq!(fs::read(&dst).unwrap() == old, !renamed, "{step}: the old file or the new one");
            assert_eq!(file::verify_file(&dst).unwrap(), file::Verified::Ok, "{step}");
            assert_eq!(levels(&m), 2, "{step}: the edit is in the working file");
            save_project_file(&work, &dst, &mut go).unwrap();
            no_temp(&d);
            let db = Connection::open(&dst).unwrap();
            let n: i64 = db.query_row("SELECT count(*) FROM level", [], |r| r.get(0)).unwrap();
            assert_eq!(n, 2, "{step}");
            drop((db, m));
            let _ = fs::remove_dir_all(d);
        }
    }

    /// Another program died in a transaction on the file: its journal belongs to the old content.
    #[test]
    fn a_journal_left_beside_the_file_does_not_roll_back_into_the_new_one() {
        let d = dir("hot-journal");
        let (work, live, dst) = (d.join("work.ddc"), d.join("live.ddc"), d.join("p.ddc"));
        let mut m = working(&work, 1);
        save_project_file(&work, &live, &mut go).unwrap();
        let db = Connection::open(&live).unwrap();
        // one page of cache: changed pages and their journal reach the disk before the commit
        db.execute_batch(
            "PRAGMA cache_size=1; BEGIN IMMEDIATE; CREATE TABLE filler(x);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<500)
             INSERT INTO filler SELECT randomblob(2000) FROM n;",
        )
        .unwrap();
        fs::copy(&live, &dst).unwrap();
        fs::copy(side(&live, "-journal"), side(&dst, "-journal")).unwrap();
        db.execute_batch("ROLLBACK;").unwrap();
        drop(db);
        assert_ne!(fs::read(side(&dst, "-journal")).unwrap()[0], 0, "the journal is a live one");
        m.add_level("new", 9.0).unwrap();
        save_project_file(&work, &dst, &mut go).unwrap();
        assert!(!side(&dst, "-journal").exists());
        assert_eq!(file::verify_file(&dst).unwrap(), file::Verified::Ok);
        let db = Connection::open(&dst).unwrap();
        let n: i64 = db.query_row("SELECT count(*) FROM level", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        drop((db, m));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_successful_save_clears_what_a_crash_left_beside_the_file() {
        let d = dir("stale");
        let (work, dst) = (d.join("work.ddc"), d.join("p.ddc"));
        let m = working(&work, 1);
        save_project_file(&work, &dst, &mut go).unwrap();
        let (dead, dead_log) = (
            d.join("p.ddc.tmp-99-0-1"),
            d.join("p.ddc.tmp-99-0-1-journal"),
        );
        fs::write(&dead, b"half a copy").unwrap();
        fs::write(&dead_log, b"log").unwrap();
        // a backup and another project are not this file's temp
        let (bak, other) = (d.join("p.ddc.bak-v3"), d.join("p2.ddc.tmp-99-0-1"));
        fs::write(&bak, b"backup").unwrap();
        fs::write(&other, b"other").unwrap();
        // a failed save takes nothing away
        let occupied = d.join("folder.ddc");
        fs::create_dir_all(&occupied).unwrap();
        assert!(save_project_file(&work, &occupied, &mut go).is_err());
        assert!(dead.exists());
        save_project_file(&work, &dst, &mut go).unwrap();
        assert!(!dead.exists() && !dead_log.exists());
        assert!(bak.exists() && other.exists());
        drop(m);
        let _ = fs::remove_dir_all(d);
    }

    #[cfg(windows)]
    #[test]
    fn rename_waits_for_a_scanner_longer_than_two_seconds() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("scan");
        let (work, dst) = (d.join("work.ddc"), d.join("p.ddc"));
        let m = working(&work, 1);
        save_project_file(&work, &dst, &mut go).unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&dst)
            .unwrap();
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2500));
            drop(held);
        });
        save_project_file(&work, &dst, &mut go).unwrap();
        h.join().unwrap();
        // Cancel gets through while it waits, and the temp goes
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&dst)
            .unwrap();
        let mut stop = |d: u64, t: u64| -> Result<(), Error> {
            if d == 1 && t == 1 {
                return Err(Error::Invalid("cancelled".into()));
            }
            Ok(())
        };
        assert!(save_project_file(&work, &dst, &mut stop).is_err());
        drop(held);
        no_temp(&d);
        drop(m);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn second_instance_gets_busy_and_a_released_lock_leaves_nothing() {
        let d = dir("lock");
        let p = d.join("p.ddc");
        let a = ProjectLock::acquire(&p).unwrap();
        assert!(matches!(ProjectLock::acquire(&p), Err(LockError::Busy)));
        drop(a);
        assert!(!side(&p, ".lock").exists());
        drop(ProjectLock::acquire(&p).unwrap());
        // no such folder: not «busy», the caller offers read-only
        let none = d.join("missing").join("p.ddc");
        assert!(matches!(ProjectLock::acquire(&none), Err(LockError::Io(_))));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn newer_file_is_refused_and_untouched() {
        let d = dir("new");
        let p = d.join("n.ddc");
        {
            let m = Model::open(p.to_str().unwrap()).unwrap();
            m.sql()
                .execute(
                    "UPDATE meta SET value=?1 WHERE key='schema_version'",
                    [schema::VERSION + 1],
                )
                .unwrap();
        }
        let bytes = fs::read(&p).unwrap();
        let w = d.join("w.ddc");
        match open_project_copy(&p, &w, true, &mut go) {
            Err(ProjectError::Newer { found, supported }) => {
                assert_eq!((found, supported), (schema::VERSION + 1, schema::VERSION));
            }
            Err(e) => panic!("wrong error {e}"),
            Ok(_) => panic!("newer file opened"),
        }
        assert_eq!(fs::read(&p).unwrap(), bytes);
        assert!(!w.exists());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn older_file_upgrades_on_the_copy_with_a_backup() {
        let d = dir("old");
        let p = d.join("o.ddc");
        let old = schema::VERSION - 1;
        {
            let mut m = Model::open(p.to_str().unwrap()).unwrap();
            m.add_level("L1", 0.0).unwrap();
            m.sql()
                .execute("UPDATE meta SET value=?1 WHERE key='schema_version'", [old])
                .unwrap();
        }
        let w = d.join("w.ddc");
        let copies = || file::BACKUPS.with(std::cell::Cell::get);
        let before = copies();
        let o = open_project_copy(&p, &w, true, &mut go).unwrap();
        assert_eq!(copies() - before, 1, "the file is copied once, the working copy not at all");
        assert_eq!(o.model.schema_version().unwrap(), schema::VERSION);
        assert_eq!(levels(&o.model), 1);
        assert_eq!(o.upgraded_from, Some(old));
        let bak = o.backup.clone().unwrap();
        assert!(bak.exists());
        assert_eq!(
            probe_project(&p).unwrap(),
            old,
            "the file itself stays as it was"
        );
        assert_eq!(probe_project(&bak).unwrap(), old);
        assert!(
            !d.join(format!("w.ddc.bak-v{old}")).exists(),
            "no second copy beside the working file"
        );
        // the first save brings the file up to date
        save_project_file(&w, &p, &mut go).unwrap();
        assert_eq!(probe_project(&p).unwrap(), schema::VERSION);
        assert_eq!(probe_project(&bak).unwrap(), old);
        // read-only: nothing beside the file, it is never replaced from here
        let ro = d.join("r.ddc");
        fs::copy(&bak, &ro).unwrap();
        let r = open_project_copy(&ro, &d.join("w2.ddc"), false, &mut go).unwrap();
        assert!(r.backup.is_none() && r.upgraded_from == Some(old));
        assert!(!d.join(format!("r.ddc.bak-v{old}")).exists());
        drop((o, r));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn the_named_release_moves_with_the_format() {
        assert_eq!(schema::LAST_REFUSING.0, schema::VERSION, "name the last release before the new format");
    }

    #[test]
    fn another_file_at_the_same_path_gets_its_own_backup() {
        let d = dir("bak2");
        let p = d.join("o.ddc");
        let old = schema::VERSION - 1;
        let make = |name: &str| {
            let mut m = Model::open(p.to_str().unwrap()).unwrap();
            m.add_level(name, 0.0).unwrap();
            m.sql()
                .execute("UPDATE meta SET value=?1 WHERE key='schema_version'", [old])
                .unwrap();
        };
        make("first");
        let first = open_project_copy(&p, &d.join("w1.ddc"), true, &mut go).unwrap();
        let bak = first.backup.clone().unwrap();
        let bak_bytes = fs::read(&bak).unwrap();
        // nothing changed: the same copy, no new one
        let again = open_project_copy(&p, &d.join("w2.ddc"), true, &mut go).unwrap();
        assert_eq!(again.backup.as_ref(), Some(&bak));
        drop((first, again));
        // another file arrives at this path: its content must not go without a copy
        fs::remove_file(&p).unwrap();
        make("second");
        fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(web_time::SystemTime::now() + Duration::from_secs(3600))
            .unwrap();
        let o = open_project_copy(&p, &d.join("w3.ddc"), true, &mut go).unwrap();
        let bak2 = o.backup.clone().unwrap();
        assert_ne!(bak2, bak);
        assert_eq!(fs::read(&bak).unwrap(), bak_bytes, "the older copy stays");
        let copy = Connection::open_with_flags(&bak2, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let n: i64 = copy
            .query_row("SELECT count(*) FROM level WHERE name='second'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 1, "the toast names a copy of this file");
        drop((o, copy));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_checked_snapshot_tells_good_from_broken() {
        let d = dir("chk");
        let work = d.join("w.ddc");
        let m = working(&work, 1);
        let snap = autosave_file(&work, &d.join("n.ddc"), 3).unwrap();
        assert!(crate::check_snapshot(&snap).is_ok());
        fs::write(&snap, vec![0x5Au8; 8192]).unwrap();
        assert!(crate::check_snapshot(&snap).is_err());
        drop(m);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn not_a_project_and_damaged_are_told_apart() {
        let d = dir("bad");
        let empty = d.join("e.ddc");
        fs::write(&empty, b"").unwrap();
        assert!(matches!(
            probe_project(&empty),
            Err(ProjectError::NotProject(_))
        ));
        let junk = d.join("j.ddc");
        fs::write(&junk, vec![0x5Au8; 8192]).unwrap();
        assert!(matches!(
            probe_project(&junk),
            Err(ProjectError::Damaged(_))
        ));
        let gone = d.join("gone.ddc");
        assert!(matches!(probe_project(&gone), Err(ProjectError::Model(_))));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn autosave_of_a_working_file_runs_on_a_second_connection() {
        let d = dir("auto");
        let work = d.join("w.ddc");
        let m = working(&work, 2);
        let virt = d.join("name.ddc");
        let snap = autosave_file(&work, &virt, 3).unwrap();
        assert_eq!(crate::snapshots_of(&virt), vec![snap]);
        assert!(autosave_file(&d.join("gone.ddc"), &virt, 3).is_err());
        drop(m);
        let _ = fs::remove_dir_all(d);
    }

    /// The lock files as another computer leaves them.
    fn lock_of(target: &Path, pid: &str, host: &str, inside: bool) {
        fs::write(side(target, ".lock"), if inside { pid } else { "" }).unwrap();
        fs::write(side(target, ".lock.pid"), pid).unwrap();
        fs::write(side(target, ".lock.host"), format!("{pid}\n{host}\nmark-{host}")).unwrap();
    }

    #[test]
    fn the_guard_is_asked_before_the_rename_and_can_stop_it() {
        let d = dir("guard");
        let (work, dst) = (d.join("work.ddc"), d.join("house.ddc"));
        let m = working(&work, 1);
        fs::write(&dst, b"arrived").unwrap();
        let mut seen = 0;
        let r = save_project_file_guarded(&work, &dst, &mut go, &mut |tmp, to| {
            seen += 1;
            assert!(tmp.exists() && fs::read(to).unwrap() == b"arrived");
            Err(Error::Invalid("stop".into()))
        });
        assert!(r.is_err());
        assert_eq!((seen, fs::read(&dst).unwrap()), (1, b"arrived".to_vec()));
        no_temp(&d);
        m.save_project_guarded(&dst, &mut go, &mut |_, _| {
            seen += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, 2);
        assert_ne!(fs::read(&dst).unwrap(), b"arrived");
        drop(m);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_lock_of_another_computer_stays_until_the_person_takes_it_over() {
        let d = dir("lockhost");
        let p = d.join("house.ddc");
        lock_of(&p, "999999", "FAR-AWAY", true);
        assert!(matches!(ProjectLock::acquire(&p), Err(LockError::Busy)));
        assert_eq!(ProjectLock::holder_pid(&p), None, "no window here to switch to");
        assert!(side(&p, ".lock").exists() && side(&p, ".lock.host").exists());
        let shown = ProjectLock::other_computer(&p).unwrap();
        assert_eq!(shown.host, "FAR-AWAY");
        assert!(ProjectLock::may_take_over(&p));
        // the question was about a computer that is not the holder any more
        lock_of(&p, "999998", "THIRD", true);
        assert!(matches!(ProjectLock::take_over(&p, &shown), Err(LockError::Busy)));
        assert_eq!(ProjectLock::other_computer(&p).unwrap().host, "THIRD");
        let shown = ProjectLock::other_computer(&p).unwrap();
        let mine = ProjectLock::take_over(&p, &shown).unwrap();
        assert!(mine.is_ours() && ProjectLock::other_computer(&p).is_none());
        assert!(matches!(ProjectLock::acquire(&p), Err(LockError::Busy)));
        drop(mine);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0, "nothing is left beside the project");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_holder_is_named_with_the_person_when_known() {
        let d = dir("lockwho");
        let p = d.join("house.ddc");
        lock_of(&p, "999999", "FAR-AWAY", true);
        assert_eq!(ProjectLock::other_computer(&p).unwrap().who(), "FAR-AWAY");
        fs::write(side(&p, ".lock.host"), "999999\nFAR-AWAY\nmark\nAnna").unwrap();
        assert_eq!(ProjectLock::other_computer(&p).unwrap().who(), "Anna, FAR-AWAY");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_lock_holds_a_persons_name_only_between_being_given_and_taken_back() {
        let d = dir("lockname");
        let p = d.join("house.ddc");
        let mut lock = ProjectLock::acquire(&p).unwrap();
        let lines = || -> Vec<String> {
            let t = fs::read_to_string(side(&p, ".lock.host")).unwrap();
            t.lines().map(str::to_string).collect()
        };
        assert_eq!(lines().len(), 3, "process, computer and mark only");
        assert!(lock.name_person(" Anna\n"));
        assert_eq!(lines()[3], "Anna");
        assert!(lock.is_ours());
        assert!(lock.name_person(""));
        assert_eq!(lines().len(), 3);
        drop(lock);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
        let _ = fs::remove_dir_all(d);
    }

    /// The lock file of a Windows computer is empty, and its handle may be lost while it lives.
    #[test]
    fn an_empty_lock_of_another_computer_is_not_taken_silently() {
        let d = dir("lockempty");
        let p = d.join("house.ddc");
        lock_of(&p, "999999", "FAR-AWAY", false);
        assert_eq!(ProjectLock::holder_pid(&p), None);
        assert!(matches!(ProjectLock::acquire(&p), Err(LockError::Busy)));
        let shown = ProjectLock::other_computer(&p).expect("nothing was removed");
        assert_eq!(shown.host, "FAR-AWAY");
        drop(ProjectLock::take_over(&p, &shown).unwrap());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
        let _ = fs::remove_dir_all(d);
    }

    /// Another computer took the lock after the handle was lost: its names stay.
    #[cfg(windows)]
    #[test]
    fn a_lost_handle_does_not_remove_the_names_of_the_next_holder() {
        let d = dir("lockhandle");
        let p = d.join("house.ddc");
        let lock = ProjectLock::acquire(&p).unwrap();
        assert!(lock.is_ours());
        fs::write(side(&p, ".lock.pid"), "999999").unwrap();
        fs::write(side(&p, ".lock.host"), "999999\nFAR-AWAY\nmark").unwrap();
        assert!(!lock.is_ours());
        drop(lock);
        assert_eq!(ProjectLock::other_computer(&p).unwrap().host, "FAR-AWAY");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_lock_without_a_computer_name_works_as_before() {
        let d = dir("lockold");
        let p = d.join("house.ddc");
        fs::write(side(&p, ".lock"), "999999").unwrap();
        fs::write(side(&p, ".lock.pid"), "999999").unwrap();
        drop(ProjectLock::acquire(&p).unwrap());
        // an older program took the lock after another computer: the name is not its own
        lock_of(&p, "999999", "FAR-AWAY", true);
        fs::write(side(&p, ".lock"), "999998").unwrap();
        assert!(ProjectLock::other_computer(&p).is_none());
        drop(ProjectLock::acquire(&p).unwrap());
        // the program's own files on this computer never ask about the name
        lock_of(&p, "999999", "FAR-AWAY", true);
        drop(ProjectLock::acquire_local(&p).unwrap());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn the_pid_files_hold_only_the_pid_older_programs_read() {
        let d = dir("lockplain");
        let p = d.join("house.ddc");
        let lock = ProjectLock::acquire(&p).unwrap();
        let pid = std::process::id().to_string();
        assert_eq!(fs::read_to_string(side(&p, ".lock.pid")).unwrap(), pid);
        if cfg!(not(windows)) {
            assert_eq!(fs::read_to_string(side(&p, ".lock")).unwrap(), pid);
        }
        drop(lock);
        let _ = fs::remove_dir_all(d);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_lock_taken_over_elsewhere_is_not_removed_by_its_old_holder() {
        let d = dir("locklost");
        let p = d.join("house.ddc");
        let lock = ProjectLock::acquire(&p).unwrap();
        assert!(lock.is_ours());
        lock_of(&p, "999999", "FAR-AWAY", true);
        assert!(!lock.is_ours());
        drop(lock);
        assert_eq!(ProjectLock::other_computer(&p).unwrap().host, "FAR-AWAY");
        let _ = fs::remove_dir_all(d);
    }
}
