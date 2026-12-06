// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Level claims beside a project file in a shared folder: each person edits their own copy and
//! merges ([`crate::merge`]); a claim says who works on a level now, so a colleague is told before
//! editing the same level and two people work on different levels at the same time.
//! The claims live in `<file>.claims.json`; every change takes `<file>.claims.lock` (create-new),
//! writes a temp file and renames it, so two writers never lose each other's claims.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// A claim not renewed this long is dropped: its holder closed the file without releasing it.
pub const STALE: Duration = Duration::from_secs(12 * 60 * 60);
/// A lock file older than this was left by a crashed writer.
const LOCK_STALE: Duration = Duration::from_secs(30);
const LOCK_WAIT: Duration = Duration::from_secs(3);

/// Who claims: the person and the computer, so one person on two computers is two holders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub who: String,
    pub host: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    pub level: i64,
    #[serde(flatten)]
    pub holder: Holder,
    /// Seconds since the Unix epoch of the claim or its last renewal.
    pub at: u64,
}

#[derive(Debug)]
pub enum ClaimError {
    /// Somebody else works on this level.
    Held(Claim),
    Io(std::io::Error),
}

impl std::fmt::Display for ClaimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Held(c) => write!(f, "level {} is claimed by {} on {}", c.level, c.holder.who, c.holder.host),
            Self::Io(e) => write!(f, "claims file: {e}"),
        }
    }
}

impl std::error::Error for ClaimError {}

pub fn claims_path(project: &Path) -> PathBuf {
    side(project, ".claims.json")
}

fn side(project: &Path, ext: &str) -> PathBuf {
    let mut s = project.as_os_str().to_owned();
    s.push(ext);
    PathBuf::from(s)
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Live claims at `now`; a missing or unreadable file has none (claims only warn, never block reading).
pub fn read(project: &Path, now: SystemTime) -> Vec<Claim> {
    let all: Vec<Claim> = fs::read(claims_path(project))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let now = secs(now);
    all.into_iter().filter(|c| now.saturating_sub(c.at) < STALE.as_secs()).collect()
}

/// The holder of `level` other than `me`, if any.
pub fn held_by_other(project: &Path, level: i64, me: &Holder, now: SystemTime) -> Option<Claim> {
    read(project, now).into_iter().find(|c| c.level == level && &c.holder != me)
}

/// Claims `level` for `me` (or renews it); refused with the other holder while theirs is live.
pub fn claim(project: &Path, level: i64, me: &Holder, now: SystemTime) -> Result<(), ClaimError> {
    change(project, now, |cs| {
        if let Some(c) = cs.iter().find(|c| c.level == level && &c.holder != me) {
            return Err(ClaimError::Held(c.clone()));
        }
        cs.retain(|c| c.level != level);
        cs.push(Claim { level, holder: me.clone(), at: secs(now) });
        Ok(())
    })
}

/// Releases `me`'s claims: on one level, or all of them (`None`, when the file is closed).
pub fn release(project: &Path, level: Option<i64>, me: &Holder, now: SystemTime) -> Result<(), ClaimError> {
    change(project, now, |cs| {
        cs.retain(|c| !(&c.holder == me && level.is_none_or(|l| c.level == l)));
        Ok(())
    })
}

fn change(
    project: &Path,
    now: SystemTime,
    f: impl FnOnce(&mut Vec<Claim>) -> Result<(), ClaimError>,
) -> Result<(), ClaimError> {
    let lock = side(project, ".claims.lock");
    let _guard = take_lock(&lock)?;
    let mut cs = read(project, now);
    f(&mut cs)?;
    cs.sort_by_key(|c| c.level);
    let path = claims_path(project);
    if cs.is_empty() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(ClaimError::Io(e)),
            _ => Ok(()),
        };
    }
    let tmp = side(project, &format!(".claims.{}.tmp", std::process::id()));
    let body = serde_json::to_vec_pretty(&cs).map_err(|e| ClaimError::Io(e.into()))?;
    fs::write(&tmp, body).map_err(ClaimError::Io)?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        ClaimError::Io(e)
    })
}

struct LockGuard(PathBuf);

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn take_lock(lock: &Path) -> Result<LockGuard, ClaimError> {
    let start = std::time::Instant::now();
    loop {
        match fs::OpenOptions::new().write(true).create_new(true).open(lock) {
            Ok(_) => return Ok(LockGuard(lock.to_path_buf())),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                let old = fs::metadata(lock)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > LOCK_STALE);
                if old {
                    let _ = fs::remove_file(lock);
                    continue;
                }
                if start.elapsed() > LOCK_WAIT {
                    return Err(ClaimError::Io(e));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(ClaimError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(n: &str) -> Holder {
        Holder { who: n.into(), host: "pc".into() }
    }

    #[test]
    fn two_people_claim_different_levels_and_the_same_level_is_refused_until_released() {
        let dir = std::env::temp_dir().join(format!("ddc-claims-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("house.ddc");
        let now = SystemTime::now();
        let (a, b) = (who("Anna"), who("Ben"));
        claim(&p, 1, &a, now).unwrap();
        claim(&p, 2, &b, now).unwrap();
        claim(&p, 1, &a, now).expect("renewing one's own claim");
        match claim(&p, 1, &b, now) {
            Err(ClaimError::Held(c)) => assert_eq!(c.holder, a),
            other => panic!("Ben took Anna's level: {other:?}"),
        }
        assert_eq!(held_by_other(&p, 2, &a, now).map(|c| c.holder), Some(b.clone()));
        assert!(held_by_other(&p, 2, &b, now).is_none(), "one's own claim is no warning");
        let levels: Vec<i64> = read(&p, now).iter().map(|c| c.level).collect();
        assert_eq!(levels, [1, 2]);

        // closing the file releases all of Anna's claims; a forgotten claim goes stale
        release(&p, None, &a, now).unwrap();
        claim(&p, 1, &b, now).unwrap();
        assert!(held_by_other(&p, 1, &a, now + STALE).is_none(), "a stale claim is dropped");
        claim(&p, 1, &a, now + STALE).unwrap();
        release(&p, None, &a, now + STALE).unwrap();
        assert!(read(&p, now + STALE).is_empty());
        assert!(!claims_path(&p).exists() && !side(&p, ".claims.lock").exists(), "nothing left behind");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lock_left_by_a_crashed_writer_does_not_block_for_ever() {
        let dir = std::env::temp_dir().join(format!("ddc-claims-lock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("house.ddc");
        let lock = side(&p, ".claims.lock");
        fs::write(&lock, b"").unwrap();
        let f = fs::File::options().write(true).open(&lock).unwrap();
        f.set_modified(SystemTime::now() - LOCK_STALE * 2).unwrap();
        drop(f);
        claim(&p, 3, &who("Anna"), SystemTime::now()).unwrap();
        assert_eq!(read(&p, SystemTime::now()).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
