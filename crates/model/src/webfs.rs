// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Files of the browser build: the part of `std::fs` the readers and writers use, over a store in
//! the page's memory. `ddc_model::fs` is this module on wasm32 and `std::fs` everywhere else, so
//! one code path reads a chosen file and writes an export in both. The app puts the bytes of chosen
//! files here and hands what is written into its download folder to the person.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::wtime::{to_std, StdTime, STD_EPOCH};

#[derive(Clone)]
struct Node {
    /// `None`: a chosen file whose bytes stay with the browser; only its size is known here.
    data: Option<Arc<Vec<u8>>>,
    len: u64,
    modified: StdTime,
}

static STORE: Mutex<BTreeMap<PathBuf, Node>> = Mutex::new(BTreeMap::new());

fn store() -> MutexGuard<'static, BTreeMap<PathBuf, Node>> {
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}

/// `a/./b/../c` as `a/c`: one file has one key.
fn key(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

fn missing(p: &Path) -> io::Error {
    io::Error::new(ErrorKind::NotFound, format!("{}: not found", p.display()))
}

fn now() -> StdTime {
    to_std(web_time::SystemTime::now())
}

fn node(p: &Path) -> io::Result<Node> {
    store().get(&key(p)).cloned().ok_or_else(|| missing(p))
}

/// A folder is any path some file lies under.
fn is_dir(p: &Path) -> bool {
    let k = key(p);
    store().keys().any(|f| f != &k && f.starts_with(&k))
}

/// A chosen file whose bytes are not read yet: its size and time, `modified_ms` since 1970.
pub fn announce(path: &Path, len: u64, modified_ms: u64) {
    let modified = STD_EPOCH + Duration::from_millis(modified_ms);
    store().insert(key(path), Node { data: None, len, modified });
}

/// The bytes of an announced file; its time stays.
pub fn fill(path: &Path, bytes: Vec<u8>) {
    let mut s = store();
    let modified = s.get(&key(path)).map_or_else(now, |n| n.modified);
    let len = bytes.len() as u64;
    s.insert(key(path), Node { data: Some(Arc::new(bytes)), len, modified });
}

/// Frees the bytes of every announced file of at least `min` bytes; names, sizes and times stay.
pub fn release_all(under: &Path, min: u64) {
    for (p, n) in store().iter_mut() {
        if n.len >= min && p.starts_with(under) {
            n.data = None;
        }
    }
}

/// Frees the bytes of `path` and keeps its name, size and time.
pub fn release(path: &Path) {
    if let Some(n) = store().get_mut(&key(path)) {
        n.data = None;
    }
}

#[derive(Clone, Debug)]
pub struct Metadata {
    len: u64,
    dir: bool,
    modified: StdTime,
}

impl Metadata {
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn is_file(&self) -> bool {
        !self.dir
    }
    pub fn is_dir(&self) -> bool {
        self.dir
    }
    pub fn modified(&self) -> io::Result<StdTime> {
        Ok(self.modified)
    }
}

pub fn metadata(p: impl AsRef<Path>) -> io::Result<Metadata> {
    let p = p.as_ref();
    match node(p) {
        Ok(n) => Ok(Metadata { len: n.len, dir: false, modified: n.modified }),
        Err(_) if is_dir(p) => Ok(Metadata { len: 0, dir: true, modified: STD_EPOCH }),
        Err(e) => Err(e),
    }
}

pub fn exists(p: impl AsRef<Path>) -> io::Result<bool> {
    Ok(metadata(p).is_ok())
}

pub fn read(p: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    Ok(File::open(p)?.data.as_ref().clone())
}

pub fn read_to_string(p: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(p)?).map_err(|e| io::Error::new(ErrorKind::InvalidData, e))
}

pub fn write(p: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let data = Arc::new(bytes.as_ref().to_vec());
    let len = data.len() as u64;
    store().insert(key(p.as_ref()), Node { data: Some(data), len, modified: now() });
    Ok(())
}

pub fn remove_file(p: impl AsRef<Path>) -> io::Result<()> {
    store().remove(&key(p.as_ref())).map(|_| ()).ok_or_else(|| missing(p.as_ref()))
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let mut s = store();
    let n = s.remove(&key(from.as_ref())).ok_or_else(|| missing(from.as_ref()))?;
    s.insert(key(to.as_ref()), n);
    Ok(())
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    let data = File::open(from)?.data.clone();
    let len = data.len() as u64;
    store().insert(key(to.as_ref()), Node { data: Some(data), len, modified: now() });
    Ok(len)
}

pub fn canonicalize(p: impl AsRef<Path>) -> io::Result<PathBuf> {
    metadata(&p).map(|_| key(p.as_ref()))
}

/// Folders exist as soon as a file lies in them.
pub fn create_dir_all(_: impl AsRef<Path>) -> io::Result<()> {
    Ok(())
}

pub fn remove_dir_all(p: impl AsRef<Path>) -> io::Result<()> {
    let k = key(p.as_ref());
    store().retain(|f, _| !f.starts_with(&k));
    Ok(())
}

/// Files directly in the folder `dir`, by name.
pub fn files_in(dir: &Path) -> Vec<PathBuf> {
    let k = key(dir);
    store().keys().filter(|f| f.parent() == Some(k.as_path())).cloned().collect()
}

/// Open file. A writer's bytes are in the store after each `write`, so nothing is lost when a
/// caller drops it without `flush`.
#[derive(Debug)]
pub struct File {
    path: PathBuf,
    data: Arc<Vec<u8>>,
    at: u64,
    modified: StdTime,
    writes: bool,
}

impl File {
    pub fn open(p: impl AsRef<Path>) -> io::Result<File> {
        let n = node(p.as_ref())?;
        let data = n.data.ok_or_else(|| {
            io::Error::new(ErrorKind::WouldBlock, format!("{}: not read yet", p.as_ref().display()))
        })?;
        Ok(File { path: key(p.as_ref()), data, at: 0, modified: n.modified, writes: false })
    }

    pub fn create(p: impl AsRef<Path>) -> io::Result<File> {
        write(&p, [])?;
        let mut f = File::open(p)?;
        f.writes = true;
        Ok(f)
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        Ok(Metadata { len: self.data.len() as u64, dir: false, modified: self.modified })
    }

    /// Fills `buf` from `off` without moving the position.
    pub fn read_exact_at(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        let from = off as usize;
        let part = self.data.get(from..from.saturating_add(buf.len())).ok_or(ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(part);
        Ok(())
    }

    pub fn sync_all(&self) -> io::Result<()> {
        self.store();
        Ok(())
    }

    fn store(&self) {
        if self.writes {
            let len = self.data.len() as u64;
            store().insert(self.path.clone(), Node { data: Some(self.data.clone()), len, modified: self.modified });
        }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        // a file removed or renamed while open is not brought back
        if self.writes && store().contains_key(&self.path) {
            self.store();
        }
    }
}

impl Read for File {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let from = (self.at as usize).min(self.data.len());
        let n = (&self.data[from..]).read(buf)?;
        self.at += n as u64;
        Ok(n)
    }
}

impl Write for File {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.writes {
            return Err(io::Error::new(ErrorKind::PermissionDenied, "the file is open for reading"));
        }
        // the store holds no second reference while the file is open, or every write would copy it
        if let Some(n) = store().get_mut(&self.path) {
            n.data = Some(Arc::default());
        }
        let v = Arc::make_mut(&mut self.data);
        let at = self.at as usize;
        if v.len() < at {
            v.resize(at, 0);
        }
        let over = (v.len() - at).min(buf.len());
        v[at..at + over].copy_from_slice(&buf[..over]);
        v.extend_from_slice(&buf[over..]);
        self.at += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.store();
        Ok(())
    }
}

impl Seek for File {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => (self.data.len() as u64).checked_add_signed(d),
            SeekFrom::Current(d) => self.at.checked_add_signed(d),
        };
        self.at = at.ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "seek before the start"))?;
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_file_has_its_size_before_its_bytes() {
        let p = Path::new("/webfs-a/plan.dxf");
        announce(p, 4, 86_400_000);
        let m = metadata(p).unwrap();
        assert!(m.is_file() && m.len() == 4);
        assert_eq!(m.modified().unwrap(), STD_EPOCH + Duration::from_secs(86_400));
        assert_eq!(read(p).unwrap_err().kind(), ErrorKind::WouldBlock);
        fill(p, b"0\nSE".to_vec());
        assert_eq!(read("/webfs-a/./x/../plan.dxf").unwrap(), b"0\nSE");
        assert_eq!(metadata(p).unwrap().modified().unwrap(), STD_EPOCH + Duration::from_secs(86_400));
        release_all(Path::new("/webfs-a"), 5);
        assert!(read(p).is_ok(), "a small file stays");
        release_all(Path::new("/webfs-a"), 1);
        assert!(read(p).is_err());
        fill(p, b"0\nSE".to_vec());
        release(p);
        assert!(read(p).is_err() && metadata(p).unwrap().len() == 4);
        assert!(metadata("/webfs-a").unwrap().is_dir() && metadata("/webfs-none").is_err());
    }

    #[test]
    fn a_writer_seeks_back_and_its_bytes_arrive_without_a_flush() {
        let p = Path::new("/webfs-b/out.zip");
        {
            let mut f = File::create(p).unwrap();
            f.write_all(b"....body").unwrap();
            f.seek(SeekFrom::Start(0)).unwrap();
            f.write_all(b"head").unwrap();
            f.seek(SeekFrom::End(0)).unwrap();
            f.write_all(b"+tail").unwrap();
        }
        assert_eq!(read(p).unwrap(), b"headbody+tail");
        let mut f = File::open(p).unwrap();
        assert!(f.write(b"x").is_err(), "a reader cannot write");
        f.seek(SeekFrom::Start(9)).unwrap();
        let mut s = String::new();
        f.read_to_string(&mut s).unwrap();
        assert_eq!(s, "tail");
    }

    #[test]
    fn a_temporary_file_takes_its_final_name() {
        write("/webfs-c/a.tmp", b"new").unwrap();
        write("/webfs-c/a.csv", b"old").unwrap();
        rename("/webfs-c/a.tmp", "/webfs-c/a.csv").unwrap();
        assert_eq!(files_in(Path::new("/webfs-c")), [PathBuf::from("/webfs-c/a.csv")]);
        assert_eq!(read("/webfs-c/a.csv").unwrap(), b"new");
        // a writer closed after its file was taken away does not bring it back
        let f = File::create("/webfs-c/b").unwrap();
        remove_file("/webfs-c/b").unwrap();
        drop(f);
        assert!(!exists("/webfs-c/b").unwrap());
        remove_dir_all("/webfs-c").unwrap();
        assert!(metadata("/webfs-c").is_err());
    }
}
