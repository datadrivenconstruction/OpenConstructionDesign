// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Versions of a project file that somebody else wrote: watched for until the moment a save
//! replaces the file, set aside, and removed only when the person says so.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use ddc_model::{Error, OpMark, ProjectLock};

use super::{
    content_of, file_stamp, forget_kept, is_kept_version, keep_copy, keep_step, kept_dir,
    kept_record, record_lines,
};

/// So many kept versions of one project are normal; past it a save says how much they take.
pub(crate) const KEPT_TOLD: usize = 5;

/// Follows the target of one save up to its rename, on whatever thread that happens.
#[derive(Clone, Default)]
pub(crate) struct Outside(Arc<Mutex<Seen>>);

#[derive(Default)]
struct Seen {
    /// [`file_stamp`] of the target as the person knows it.
    stamp: Option<String>,
    kept: Vec<PathBuf>,
    refused: Option<io::Error>,
    /// The merge that brought the target's version in; the new file must hold it.
    merge: Option<OpMark>,
    /// The save stopped because that merge was undone before the copy was taken.
    undone: bool,
    /// The new file's own stamp: a rename does not change it.
    written: Option<String>,
}

impl Outside {
    /// To be taken once the target is locked, before anything looks at it.
    pub(crate) fn watch(target: &Path) -> Self {
        let stamp = file_stamp(target);
        Self(Arc::new(Mutex::new(Seen { stamp, ..Seen::default() })))
    }

    pub(crate) fn holding(self, merge: Option<OpMark>) -> Self {
        self.with(|s| s.merge = merge);
        self
    }

    fn with<T>(&self, run: impl FnOnce(&mut Seen) -> T) -> T {
        run(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The guard of the rename: a version that arrived since is set aside first; when it cannot
    /// be, the save stops with that version in place.
    pub(crate) fn before_rename(&self, tmp: &Path, target: &Path) -> Result<(), Error> {
        self.with(|s| {
            if s.merge.map_or(Ok(true), |m| m.stands_in(tmp))? {
                s.merge = None;
            } else {
                s.undone = true;
                return Err(io::Error::from(io::ErrorKind::ResourceBusy).into());
            }
            // it may change again while it is copied
            for _ in 0..3 {
                let now = file_stamp(target);
                // a share that does not answer is no proof that nothing is there
                let there = target.try_exists()?;
                if !there || (now.is_some() && now == s.stamp) {
                    s.written = file_stamp(tmp);
                    return Ok(());
                }
                match set_aside(target, now.as_deref().unwrap_or("0")) {
                    Ok(kept) => {
                        s.kept.push(kept);
                        if now.is_none() {
                            // no time to compare: the copy just made is all that can be done
                            s.written = file_stamp(tmp);
                            return Ok(());
                        }
                        s.stamp = now;
                    }
                    Err(e) => {
                        let copy = io::Error::new(e.kind(), e.to_string());
                        s.refused = Some(e);
                        return Err(copy.into());
                    }
                }
            }
            Err(io::Error::from(io::ErrorKind::ResourceBusy).into())
        })
    }

    pub(crate) fn take_kept(&self) -> Vec<PathBuf> {
        self.with(|s| std::mem::take(&mut s.kept))
    }

    /// Why the save stopped, when that was a version that could not be set aside.
    pub(crate) fn take_refused(&self) -> Option<io::Error> {
        self.with(|s| s.refused.take())
    }

    pub(crate) fn undone(&self) -> bool {
        self.with(|s| s.undone)
    }

    pub(crate) fn written(&self) -> Option<String> {
        self.with(|s| s.written.clone())
    }
}

/// Copies the version `now` of `target` beside it, or into the program's data folder.
pub(crate) fn set_aside(target: &Path, now: &str) -> io::Result<PathBuf> {
    let stem = target.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let at = now.split(' ').next().unwrap_or_default();
    let beside = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let refused = match keep_copy(target, beside, &stem, at, kept_record().as_deref()) {
        Ok(kept) => return Ok(kept),
        Err(e) => e,
    };
    let Some(dir) = kept_dir() else {
        return Err(refused);
    };
    std::fs::create_dir_all(&dir)?;
    let secs = at.parse::<i64>().unwrap_or_default() / 1_000_000_000;
    let (y, m, d, ..) = crate::ai::ui::logic::civil_utc(secs);
    keep_copy(target, &dir, &stem, &format!("{y:04}-{m:02}-{d:02}"), None)
}

/// One kept version as the review lists it.
#[derive(Clone, Debug)]
pub(crate) struct KeptFile {
    pub path: PathBuf,
    pub bytes: u64,
    /// What the record says it held; `None` for one in the program's own folder.
    content: Option<String>,
    stamp: Option<String>,
}

#[cfg(test)]
impl KeptFile {
    /// A row for a layout probe: no file behind it.
    pub(crate) fn listed(path: PathBuf, bytes: u64) -> Self {
        KeptFile { path, bytes, content: None, stamp: None }
    }
}

fn kept_file(path: PathBuf, content: Option<String>) -> Option<KeptFile> {
    let bytes = std::fs::metadata(&path).ok().filter(|m| m.is_file())?.len();
    let stamp = file_stamp(&path);
    Some(KeptFile { path, bytes, content, stamp })
}

/// Every version this program set aside and that is still there. Reads no file contents, but asks
/// every share one lies on: not for the UI thread.
pub(crate) fn kept_files() -> Vec<KeptFile> {
    kept_where(&|_| true)
}

/// A path that is not `wanted` is never touched: its share may be gone and slow to say so.
fn kept_where(wanted: &dyn Fn(&Path) -> bool) -> Vec<KeptFile> {
    let recorded = kept_record().map(|r| record_lines(&r)).unwrap_or_default();
    let recorded = recorded.into_iter().filter(|(_, p)| wanted(p));
    let mut out: Vec<_> = recorded.filter_map(|(c, p)| kept_file(p, Some(c))).collect();
    let own = kept_dir().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    let own = own.map(|e| e.path()).filter(|p| is_kept_version(p) && wanted(p));
    out.extend(own.filter_map(|p| kept_file(p, None)));
    out
}

/// Number and size of the kept versions of `target`, wherever they lie.
pub(crate) fn kept_of(target: &Path) -> (usize, u64) {
    let head = format!("{}.kept-", target.file_stem().unwrap_or_default().to_string_lossy());
    let own = kept_dir();
    let mine = |p: &Path| {
        let near = p.parent() == target.parent() || p.parent() == own.as_deref();
        near && p.file_name().is_some_and(|f| f.to_string_lossy().starts_with(&head))
    };
    kept_where(&mine).iter().fold((0, 0), |(n, b), k| (n + 1, b + k.bytes))
}

/// Removes the versions the person chose; how many are gone. One that is open in a window or was
/// changed since it was listed stays; `stop` is asked before each.
pub(crate) fn remove_kept(chosen: &[KeptFile], stop: &dyn Fn() -> bool) -> usize {
    let gone = |k: &&KeptFile| {
        let Ok(_lock) = ProjectLock::acquire(&k.path) else {
            return false;
        };
        let same = k.stamp.is_some()
            && file_stamp(&k.path) == k.stamp
            && k.content.as_ref().is_none_or(|c| std::fs::read(&k.path).is_ok_and(|b| content_of(&b) == *c));
        if !same || keep_step("delete", || std::fs::remove_file(&k.path)).is_err() {
            return false;
        }
        if let Some(record) = kept_record() {
            forget_kept(&record, &k.path);
        }
        true
    };
    chosen.iter().take_while(|_| !stop()).filter(gone).count()
}
