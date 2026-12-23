// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Durable replacement of a user file: the new content is written beside it, synced to the
//! disk and renamed over it, so a failure or a power cut leaves the old file whole.
use ddc_model::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

/// `<name>.part` in the folder of `target`.
pub fn part_path(target: &Path) -> PathBuf {
    let mut n = target.file_name().map(|s| s.to_os_string()).unwrap_or_default();
    n.push(".part");
    target.with_file_name(n)
}

/// Flushes the content of `path` to the disk.
pub fn sync_file(path: &Path) -> std::io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    let r = fs::metadata(path).map(|_| ());
    #[cfg(not(target_arch = "wasm32"))]
    let r = fs::OpenOptions::new().write(true).open(path)?.sync_all();
    r
}

#[cfg(not(target_arch = "wasm32"))]
pub use calamine::open_workbook;

/// `calamine::open_workbook` over a file of the page.
#[cfg(target_arch = "wasm32")]
pub fn open_workbook<R, P>(path: P) -> Result<R, R::Error>
where
    R: calamine::Reader<std::io::BufReader<File>>,
    P: AsRef<Path>,
{
    R::new(std::io::BufReader::new(File::open(path)?))
}

/// `Workbook::save`; in the browser the book goes to a file of the page.
pub fn save_book(wb: &mut rust_xlsxwriter::Workbook, path: &Path) -> Result<(), rust_xlsxwriter::XlsxError> {
    #[cfg(target_arch = "wasm32")]
    let r = Ok(fs::write(path, wb.save_to_buffer()?)?);
    #[cfg(not(target_arch = "wasm32"))]
    let r = wb.save(path);
    r
}

#[cfg(windows)]
fn rename_over(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const REPLACE_EXISTING: u32 = 1;
    const WRITE_THROUGH: u32 = 8;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain(Some(0)).collect() };
    let (a, b) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated wide strings that outlive the call
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), REPLACE_EXISTING | WRITE_THROUGH) } != 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        // over the plain path limit: std knows the long form
        Some(3 | 206) => fs::rename(from, to),
        _ => Err(e),
    }
}

#[cfg(not(windows))]
fn rename_over(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)?;
    if let Some(dir) = to.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// Renames `from` over `to` and returns when the rename is on the disk.
pub fn rename_durably(from: &Path, to: &Path) -> std::io::Result<()> {
    rename_over(from, to)
}

/// Syncs the finished `part` and renames it over `target`; the part is removed on failure.
pub fn commit_part(part: &Path, target: &Path) -> std::io::Result<()> {
    let r = sync_file(part).and_then(|_| rename_over(part, target));
    if r.is_err() {
        let _ = fs::remove_file(part);
    }
    r
}

/// `part_path`, unless a file has that name already (a partial download, another writer): then
/// one with this process in it, so nobody's file is written over.
fn free_part(target: &Path) -> PathBuf {
    let plain = part_path(target);
    if !plain.is_file() {
        return plain;
    }
    own_path(target, "part")
}

/// `<name>.ddc-<process>-<random>.<ext>` beside `target`: a side file nobody else has.
pub fn own_path(target: &Path, ext: &str) -> PathBuf {
    use std::hash::{BuildHasher, Hasher};
    let name = target.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let pid = ddc_model::process_id();
    loop {
        let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let p = target.with_file_name(format!("{name}.ddc-{pid}-{random:016x}.{ext}"));
        if fs::metadata(&p).is_err() {
            return p;
        }
    }
}

/// Whether `file` is a side file [`own_path`] made for `target`.
fn is_own_side(target: &Path, file: &str) -> bool {
    let name = target.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(rest) = file.strip_prefix(&name).and_then(|r| r.strip_prefix(".ddc-")) else {
        return false;
    };
    let Some((pid, rest)) = rest.split_once('-') else {
        return false;
    };
    let Some((random, ext)) = rest.split_once('.') else {
        return false;
    };
    !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && random.len() == 16
        && random.bytes().all(|b| b.is_ascii_hexdigit())
        && ["part", "kept", "post", "unit"].contains(&ext)
}

/// Removes what a crashed write of `target` left: our own side files a day old, so that one
/// still being written by another process stays.
pub fn sweep_leftovers(target: &Path) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let Ok(all) = fs::read_dir(dir) else { return };
        let day = std::time::Duration::from_secs(24 * 3600);
        for e in all.flatten() {
            let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > day));
            if old && is_own_side(target, &e.file_name().to_string_lossy()) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (target, is_own_side);
}

/// The file a write to `target` goes to: a rename would replace a link itself and ignore the
/// read-only bit (Windows refuses the latter on its own).
pub fn resolve(target: &Path) -> Result<PathBuf, String> {
    #[cfg(unix)]
    {
        let real = match fs::symlink_metadata(target) {
            Ok(m) if m.file_type().is_symlink() => fs::canonicalize(target).map_err(|e| e.to_string())?,
            _ => target.to_path_buf(),
        };
        if fs::metadata(&real).is_ok_and(|m| m.permissions().readonly()) {
            return Err("the file is read-only".into());
        }
        Ok(real)
    }
    #[cfg(not(unix))]
    Ok(target.to_path_buf())
}

/// Runs `write` on a new file beside `target`, then commits it over `target`. On any error the
/// old file stays as it was and only the part written here is removed. A read-only `target` is
/// refused and a link keeps pointing at its file, as a direct write would have it.
pub fn replace_durably<F>(target: &Path, write: F) -> Result<(), String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    let real = resolve(target)?;
    let target = real.as_path();
    let part = free_part(target);
    if let Err(e) = write(&part) {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    commit_part(&part, target).map_err(|e| e.to_string())
}

/// `replace_durably` for content that is already in memory.
pub fn replace_durably_bytes(target: &Path, bytes: &[u8]) -> Result<(), String> {
    replace_durably(target, |p| {
        let mut f = File::create(p).map_err(|e| e.to_string())?;
        f.write_all(bytes).map_err(|e| e.to_string())?;
        f.flush().map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-fsutil-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn part_synced_before_rename() {
        let d = dir("sync");
        let t = d.join("b.xlsx");
        fs::write(&t, b"old").unwrap();
        replace_durably(&t, |p| {
            assert_eq!(p, part_path(&t));
            fs::write(p, b"new").map_err(|e| e.to_string())?;
            // the part is already there and openable for sync when the commit starts
            assert!(sync_file(p).is_ok());
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&t).unwrap(), b"new");
        assert!(!part_path(&t).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn failed_write_keeps_old_file_and_drops_part() {
        let d = dir("fail");
        let t = d.join("b.csv");
        fs::write(&t, b"old").unwrap();
        let r = replace_durably(&t, |p| {
            fs::write(p, b"half").unwrap();
            Err("boom".to_string())
        });
        assert_eq!(r, Err("boom".to_string()));
        assert_eq!(fs::read(&t).unwrap(), b"old");
        assert!(!part_path(&t).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_named_like_the_part_is_left_alone() {
        let d = dir("foreign");
        let t = d.join("b.csv");
        fs::write(part_path(&t), b"a download").unwrap();
        replace_durably_bytes(&t, b"new").unwrap();
        assert_eq!(fs::read(part_path(&t)).unwrap(), b"a download");
        assert_eq!(fs::read(&t).unwrap(), b"new");
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_and_a_read_only_file_is_refused() {
        let d = dir("link");
        let (file, link) = (d.join("real.csv"), d.join("link.csv"));
        fs::write(&file, b"old").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        replace_durably_bytes(&link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(&file).unwrap(), b"new");
        let mut p = fs::metadata(&file).unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&file, p).unwrap();
        assert!(replace_durably_bytes(&link, b"newer").is_err());
        assert_eq!(fs::read(&file).unwrap(), b"new");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn only_our_own_old_side_files_are_swept() {
        let d = dir("sweep");
        let t = d.join("m.ifc");
        let (old, young, theirs) = (own_path(&t, "post"), own_path(&t, "part"), d.join("m.ifc.part"));
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 3600);
        for f in [&old, &young, &theirs] {
            fs::write(f, b"x").unwrap();
        }
        for f in [&old, &theirs] {
            fs::OpenOptions::new().write(true).open(f).unwrap().set_modified(past).unwrap();
        }
        sweep_leftovers(&t);
        assert!(!old.exists() && young.exists() && theirs.exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn locked_target_keeps_old() {
        let d = dir("lock");
        // a folder in place of the file: the rename cannot succeed
        let t = d.join("b.xlsx");
        fs::create_dir_all(t.join("inner")).unwrap();
        assert!(replace_durably_bytes(&t, b"new").is_err());
        assert!(t.join("inner").exists());
        assert!(!part_path(&t).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn bytes_atomic_leaves_no_part() {
        let d = dir("bytes");
        let t = d.join("x.csv");
        replace_durably_bytes(&t, b"a;b\n").unwrap();
        replace_durably_bytes(&t, b"c;d\n").unwrap();
        assert_eq!(fs::read(&t).unwrap(), b"c;d\n");
        assert!(!part_path(&t).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn export_table_goes_via_part_and_leaves_none() {
        let d = dir("table");
        let t = d.join("t.xlsx");
        let head = vec!["a".to_string()];
        let rows = vec![vec![crate::xlsx::TableCell::Num(1.0)]];
        crate::xlsx::export_table(&t, "s", &head, &[""], &rows, None).unwrap();
        assert!(fs::metadata(&t).unwrap().len() > 0);
        assert!(!part_path(&t).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn schedule_export_failure_keeps_old_file() {
        let d = dir("tfail");
        // the target cannot be replaced: nothing of the old content is lost, no part remains
        let t = d.join("t.xlsx");
        fs::create_dir_all(t.join("keep")).unwrap();
        let head = vec!["a".to_string()];
        let rows = vec![vec![crate::xlsx::TableCell::Num(1.0)]];
        assert!(crate::xlsx::export_table(&t, "s", &head, &[""], &rows, None).is_err());
        assert!(t.join("keep").exists());
        assert!(!part_path(&t).exists());
        let _ = fs::remove_dir_all(&d);
    }
}
