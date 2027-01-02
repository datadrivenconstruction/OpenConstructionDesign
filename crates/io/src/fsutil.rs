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

/// All parts of a book unpacked, and the cells one sheet may span: a reader keeps every cell
/// between the first and the last used one, however few hold anything.
const MAX_BOOK_BYTES: u64 = 1 << 30;
const MAX_SHEET_CELLS: u64 = 20_000_000;

/// Whether reading this book stays within memory. What is not a readable book passes: the
/// reader itself says what is wrong with it.
pub(crate) fn check_book<RS: std::io::Read + std::io::Seek>(mut rs: RS) -> Result<(), String> {
    use calamine::{DataRef, Reader, Xlsx};
    let Ok(mut zip) = zip::ZipArchive::new(&mut rs) else { return Ok(()) };
    let mut total = 0u64;
    for i in 0..zip.len() {
        total = total.saturating_add(zip.by_index_raw(i).map_or(0, |f| f.size()));
    }
    if total > MAX_BOOK_BYTES {
        return Err(format!("unpacks to more than {} MB", MAX_BOOK_BYTES >> 20));
    }
    drop(zip);
    if rs.rewind().is_err() {
        return Ok(());
    }
    let Ok(mut wb) = Xlsx::new(rs) else { return Ok(()) };
    for name in wb.sheet_names() {
        let Ok(mut cells) = wb.worksheet_cells_reader(&name) else { continue };
        let (mut lo, mut hi) = ((u32::MAX, u32::MAX), (0, 0));
        while let Ok(Some(c)) = cells.next_cell_with_formula() {
            if matches!(c.value, DataRef::Empty) && c.formula.is_none() {
                continue;
            }
            lo = (lo.0.min(c.pos.0), lo.1.min(c.pos.1));
            hi = (hi.0.max(c.pos.0), hi.1.max(c.pos.1));
            let span = u64::from(hi.0 - lo.0 + 1) * u64::from(hi.1 - lo.1 + 1);
            if span > MAX_SHEET_CELLS {
                return Err(format!("sheet \"{name}\" spans more than {MAX_SHEET_CELLS} cells"));
            }
        }
    }
    Ok(())
}

/// `calamine::open_workbook` behind the size check; in the browser over a file of the page.
pub fn open_workbook<R, P>(path: P) -> Result<R, R::Error>
where
    R: calamine::Reader<std::io::BufReader<File>>,
    P: AsRef<Path>,
{
    type Seen = (PathBuf, u64, Option<String>);
    static PASSED: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let path = path.as_ref();
    // one import opens the same book several times
    let seen = fs::metadata(path).ok().map(|m| (path.to_path_buf(), m.len(), m.modified().ok().map(|t| format!("{t:?}"))));
    if seen.is_none() || *PASSED.lock().unwrap_or_else(|e| e.into_inner()) != seen {
        check_book(std::io::BufReader::new(File::open(path)?)).map_err(|why| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{name}: {why}"))
        })?;
        *PASSED.lock().unwrap_or_else(|e| e.into_inner()) = seen;
    }
    R::new(std::io::BufReader::new(File::open(path)?))
}

#[cfg(test)]
mod book_tests {
    use super::*;

    fn book(last: (u32, u16)) -> Vec<u8> {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let s = wb.add_worksheet();
        s.write(0, 0, 1).unwrap();
        s.write(last.0, last.1, 2).unwrap();
        wb.save_to_buffer().unwrap()
    }

    #[test]
    fn a_sheet_spanning_the_whole_grid_is_refused() {
        let e = check_book(std::io::Cursor::new(book((1_048_575, 16_383)))).unwrap_err();
        assert!(e.contains("spans more than"), "{e}");
    }

    #[test]
    fn a_book_names_this_program_and_no_person_or_path() {
        use std::io::Read;
        let bytes = named_app(book((3, 3)));
        assert_eq!(check_book(std::io::Cursor::new(bytes.clone())), Ok(()));
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut part = |name: &str| {
            let mut xml = String::new();
            zip.by_name(name).unwrap().read_to_string(&mut xml).unwrap();
            xml
        };
        let app = part("docProps/app.xml");
        assert!(app.contains("<Application>OpenConstructionDesign</Application>"), "{app}");
        let core = part("docProps/core.xml");
        for empty_or_absent in ["<dc:creator>", "<cp:lastModifiedBy>"] {
            let value = core.split(empty_or_absent).nth(1).map_or("", |t| t.split('<').next().unwrap_or(""));
            assert_eq!(value, "", "{core}");
        }
    }

    #[test]
    fn only_the_application_tag_changes_and_a_book_without_it_stays_valid() {
        let xml = "<Properties><Application>Any Writer 1.0</Application><Company>x</Company></Properties>";
        let named = "<Properties><Application>OpenConstructionDesign</Application><Company>x</Company></Properties>";
        assert_eq!(own_app(xml), named);
        let none = "<Properties><Company>x</Company></Properties>";
        assert_eq!(own_app(none), none);

        let parts = |bytes: &[u8]| {
            use std::io::Read;
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            (0..zip.len())
                .map(|i| {
                    let mut f = zip.by_index(i).unwrap();
                    let mut body = Vec::new();
                    f.read_to_end(&mut body).unwrap();
                    (f.name().unwrap().into_owned(), body)
                })
                .collect::<Vec<_>>()
        };
        let written = book((3, 3));
        let (before, after) = (parts(&written), parts(&named_app(written.clone())));
        assert_eq!(before.len(), after.len());
        for ((name, old), (same, new)) in before.iter().zip(&after) {
            assert_eq!(name, same);
            if name == "docProps/app.xml" {
                assert_eq!(own_app(std::str::from_utf8(old).unwrap()).as_bytes(), new.as_slice());
            } else {
                assert_eq!(old, new, "{name}");
            }
        }

        let mut to = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in &before {
            let body = if name == "docProps/app.xml" { none.as_bytes() } else { body.as_slice() };
            to.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut to, body).unwrap();
        }
        let bare = named_app(to.finish().unwrap().into_inner());
        assert_eq!(check_book(std::io::Cursor::new(bare.clone())), Ok(()));
        assert!(parts(&bare).iter().any(|(n, b)| n == "docProps/app.xml" && b == none.as_bytes()));
    }

    #[test]
    fn a_long_honest_sheet_still_opens() {
        assert_eq!(check_book(std::io::Cursor::new(book((500_000, 30)))), Ok(()));
    }
}

/// `Workbook::save` with this program named in the file; in the browser the book goes to a
/// file of the page.
pub fn save_book(wb: &mut rust_xlsxwriter::Workbook, path: &Path) -> Result<(), rust_xlsxwriter::XlsxError> {
    Ok(fs::write(path, named_app(wb.save_to_buffer()?))?)
}

const APP_PART: &str = "docProps/app.xml";

/// `book` with this program in `docProps/app.xml`, where the writer library names another.
/// A book that cannot be rewritten is kept as it was written.
pub(crate) fn named_app(book: Vec<u8>) -> Vec<u8> {
    rewrite_app(&book).unwrap_or(book)
}

fn rewrite_app(book: &[u8]) -> Option<Vec<u8>> {
    use std::io::{Cursor, Read};
    let mut from = zip::ZipArchive::new(Cursor::new(book)).ok()?;
    let mut to = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(book.len() + 64)));
    for i in 0..from.len() {
        if matches!(from.name_for_index(i), Some(Ok(n)) if n == APP_PART) {
            let mut xml = String::new();
            from.by_index(i).ok()?.read_to_string(&mut xml).ok()?;
            let xml = own_app(&xml);
            to.start_file(APP_PART, zip::write::SimpleFileOptions::default()).ok()?;
            to.write_all(xml.as_bytes()).ok()?;
        } else {
            to.raw_copy_file(from.by_index_raw(i).ok()?).ok()?;
        }
    }
    Some(to.finish().ok()?.into_inner())
}

/// Whatever the writer library put in `<Application>` gives way to this program.
pub(crate) fn own_app(xml: &str) -> String {
    let parts = xml.split_once("<Application>").and_then(|(head, rest)| Some((head, rest.split_once("</Application>")?.1)));
    match parts {
        Some((head, tail)) => format!("{head}<Application>OpenConstructionDesign</Application>{tail}"),
        None => xml.to_string(),
    }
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
        let past = web_time::SystemTime::now() - std::time::Duration::from_secs(48 * 3600);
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
