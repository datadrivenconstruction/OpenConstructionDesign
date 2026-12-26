// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mesh payload spool: the planner hands each generic mesh to a writer thread through a bounded
//! channel (back-pressure: the planner waits when the writer is behind), the writer appends the
//! exact row bytes to a temp file, and the commit reads them back one mesh at a time. The plan
//! keeps only offsets, so its size no longer grows with the geometry of the file. The model is
//! not touched until the plan is complete: cancel and undo stay as before.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};

/// One mesh as written: world positions, flattened triangle indices.
type Item = (Vec<[f64; 3]>, Vec<u32>);

/// Batch bytes and queue length for a memory `budget`: at most ~4 batches are alive at once
/// (being filled, two queued, being written).
pub fn sizing(budget: u64) -> (usize, usize) {
    let batch = (budget / 8).clamp(1 << 20, 16 << 20) as usize;
    (batch, 2)
}

fn bytes(it: &Item) -> usize {
    it.0.len() * 24 + it.1.len() * 4
}

/// Writer side, owned by the planner.
pub struct Sink {
    tx: Option<SyncSender<Vec<Item>>>,
    cur: Vec<Item>,
    cur_bytes: usize,
    batch: usize,
    next: u32,
    writer: Option<std::thread::JoinHandle<std::io::Result<Vec<(u64, u32, u32)>>>>,
    /// The reader's handle; the writer holds a duplicate of it.
    file: Option<File>,
    #[cfg(test)]
    path: PathBuf,
    writes: Arc<std::sync::atomic::AtomicUsize>,
    /// Milliseconds each write takes on top, for the test of a slow disk.
    #[cfg(test)]
    slow: Arc<std::sync::atomic::AtomicU64>,
    /// Most bytes waiting in memory at once (the batch being filled plus the queue), for tests.
    peak: Arc<std::sync::atomic::AtomicUsize>,
    queued: Arc<std::sync::atomic::AtomicUsize>,
}

impl Sink {
    pub fn new(budget: u64) -> std::io::Result<Sink> {
        let (batch, depth) = sizing(budget);
        let nanos = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = ddc_model::temp_dir().join(spool_name(ddc_model::process_id(), nanos, seq));
        let file = scratch(&path)?;
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        #[cfg(test)]
        let slow = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let out = Counted {
            file: file.try_clone()?,
            writes: writes.clone(),
            #[cfg(test)]
            slow: slow.clone(),
        };
        let (tx, rx) = sync_channel::<Vec<Item>>(depth);
        let queued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let q = queued.clone();
        let writer = std::thread::Builder::new()
            .name("ifc-mesh-spool".into())
            .spawn(move || write_all(out, rx, &q))?;
        Ok(Sink {
            tx: Some(tx),
            cur: vec![],
            cur_bytes: 0,
            batch,
            next: 0,
            writer: Some(writer),
            file: Some(file),
            #[cfg(test)]
            path,
            writes,
            #[cfg(test)]
            slow,
            peak: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            queued,
        })
    }

    /// Queues one mesh; returns its spool index. Blocks while the queue is full.
    pub fn push(&mut self, positions: Vec<[f64; 3]>, indices: Vec<u32>) -> u32 {
        use std::sync::atomic::Ordering::Relaxed;
        let it = (positions, indices);
        // a batch stays under its size unless one mesh alone is larger
        if self.cur_bytes + bytes(&it) > self.batch {
            self.flush();
        }
        self.cur_bytes += bytes(&it);
        self.cur.push(it);
        let held = self.cur_bytes + self.queued.load(Relaxed);
        self.peak.fetch_max(held, Relaxed);
        if self.cur_bytes >= self.batch {
            self.flush();
        }
        self.next += 1;
        self.next - 1
    }

    fn flush(&mut self) {
        if self.cur.is_empty() {
            return;
        }
        let b = std::mem::take(&mut self.cur);
        self.queued.fetch_add(self.cur_bytes, std::sync::atomic::Ordering::Relaxed);
        self.cur_bytes = 0;
        if let Some(tx) = &self.tx {
            // a writer that died reports its error in `finish`
            let _ = tx.send(b);
        }
    }

    /// Most mesh bytes held in memory at once so far.
    pub fn peak_bytes(&self) -> usize {
        self.peak.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Waits for the writer; the spool to read the meshes back from.
    pub fn finish(mut self) -> std::io::Result<Spool> {
        self.flush();
        self.tx = None;
        let offs = match self.writer.take().map(|h| h.join()) {
            Some(Ok(r)) => r?,
            Some(Err(p)) => std::panic::resume_unwind(p),
            None => vec![],
        };
        let file = self.file.take().ok_or_else(|| std::io::Error::other("spool closed"))?;
        Ok(Spool {
            file: Mutex::new(file),
            peak: self.peak_bytes(),
            offs,
            writes: self.writes.load(std::sync::atomic::Ordering::Relaxed),
            reads: Default::default(),
            read_bytes: Default::default(),
        })
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        // cancelled or failed plan: stop the writer; the file goes with its last handle
        self.tx = None;
        self.cur.clear();
        if let Some(h) = self.writer.take() {
            let _ = h.join();
        }
    }
}

/// `FILE_FLAG_DELETE_ON_CLOSE`.
#[cfg(windows)]
const DELETE_ON_CLOSE: u32 = 0x0400_0000;

/// A temp file that a crash cannot leave behind: Windows deletes it when its last handle closes
/// (a killed process closes them too), unix takes its name away at once.
fn scratch(path: &Path) -> std::io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create_new(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut o, DELETE_ON_CLOSE);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let file = o.open(path)?;
    // a start sweep of another process may have taken the name first
    #[cfg(unix)]
    let _ = std::fs::remove_file(path);
    Ok(file)
}

/// Clock and count stay apart: their sum repeats when a later count meets an earlier clock.
fn spool_name(pid: u32, nanos: u128, seq: u64) -> String {
    format!("ddc-mesh-spool-{pid}-{nanos}-{seq}.bin")
}

/// `ddc-mesh-spool-<pid>-<time>-<count>.bin` or, from earlier versions, `<pid>-<number>`.
fn is_spool(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    name.strip_prefix("ddc-mesh-spool-")
        .and_then(|r| r.strip_suffix(".bin"))
        .is_some_and(|r| matches!(r.split('-').count(), 2 | 3) && r.split('-').all(digits))
}

/// Removes `path` unless a process holds it.
#[cfg(windows)]
fn remove_unheld(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    // no sharing: the open fails while anyone has the file open
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(DELETE_ON_CLOSE)
        .open(path)
        .is_ok()
}

/// A live spool has no name here, so a named one is held by nobody.
#[cfg(not(windows))]
fn remove_unheld(path: &Path) -> bool {
    std::fs::remove_file(path).is_ok()
}

/// Removes the spools in `dir` that dead processes left (a power cut); returns how many.
pub fn sweep(dir: &Path) -> usize {
    let Ok(all) = std::fs::read_dir(dir) else { return 0 };
    all.flatten()
        .filter(|e| is_spool(&e.file_name().to_string_lossy()))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()) && remove_unheld(&e.path()))
        .count()
}

/// The spool file, counting the writes that reach it.
struct Counted {
    file: File,
    writes: Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(test)]
    slow: Arc<std::sync::atomic::AtomicU64>,
}

impl Write for Counted {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.writes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        #[cfg(test)]
        std::thread::sleep(std::time::Duration::from_millis(
            self.slow.load(std::sync::atomic::Ordering::Relaxed),
        ));
        self.file.write(b)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

fn write_all(
    file: Counted,
    rx: Receiver<Vec<Item>>,
    queued: &std::sync::atomic::AtomicUsize,
) -> std::io::Result<Vec<(u64, u32, u32)>> {
    let mut w = BufWriter::with_capacity(1 << 20, file);
    let mut at = 0u64;
    let mut offs = vec![];
    for batch in rx {
        let mut n = 0;
        for (p, i) in &batch {
            // the same little-endian layout the mesh row stores
            for q in p {
                for c in q {
                    w.write_all(&c.to_le_bytes())?;
                }
            }
            for x in i {
                w.write_all(&x.to_le_bytes())?;
            }
            let (pb, ib) = (p.len() as u32 * 24, i.len() as u32 * 4);
            offs.push((at, pb, ib));
            at += u64::from(pb) + u64::from(ib);
            n += pb as usize + ib as usize;
        }
        drop(batch);
        queued.fetch_sub(n, std::sync::atomic::Ordering::Relaxed);
    }
    w.flush()?;
    Ok(offs)
}

/// Spooled meshes, read back by index; the file goes when this is dropped.
pub struct Spool {
    file: Mutex<File>,
    peak: usize,
    offs: Vec<(u64, u32, u32)>,
    writes: usize,
    reads: std::sync::atomic::AtomicUsize,
    read_bytes: std::sync::atomic::AtomicU64,
}

impl Spool {
    pub fn len(&self) -> usize {
        self.offs.len()
    }

    /// Most mesh bytes the planner and writer held in memory at once.
    pub fn peak_bytes(&self) -> usize {
        self.peak
    }

    /// (writes to the file, meshes read back, bytes read back) so far, for tests.
    pub fn work(&self) -> (usize, usize, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.writes, self.reads.load(Relaxed), self.read_bytes.load(Relaxed))
    }

    pub fn is_empty(&self) -> bool {
        self.offs.is_empty()
    }

    /// Row bytes (positions, indices) of mesh `k`.
    pub fn read(&self, k: u32) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
        let &(at, pb, ib) = self.offs.get(k as usize).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, format!("spooled mesh {k}"))
        })?;
        let mut f = self.file.lock().unwrap_or_else(|p| p.into_inner());
        f.seek(SeekFrom::Start(at))?;
        let mut p = vec![0; pb as usize];
        f.read_exact(&mut p)?;
        let mut i = vec![0; ib as usize];
        f.read_exact(&mut i)?;
        self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.read_bytes.fetch_add(u64::from(pb) + u64::from(ib), std::sync::atomic::Ordering::Relaxed);
        Ok((p, i))
    }
}

impl std::fmt::Debug for Spool {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Spool({} meshes)", self.offs.len())
    }
}

/// Plans compare by content; the spool is where content lives, not content itself.
impl PartialEq for Spool {
    fn eq(&self, o: &Self) -> bool {
        self.offs.len() == o.offs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(k: u32) -> Item {
        let p = (0..50).map(|j| [k as f64, j as f64, 0.5]).collect();
        (p, (0..60).map(|j| j % 50).collect())
    }

    /// A disk slower than the planner fills the queue to its bound and no further.
    #[test]
    fn a_slow_writer_holds_the_planner_at_the_queue_bound() {
        let budget = 8 << 20;
        let (batch, depth) = sizing(budget);
        let mut s = Sink::new(budget).unwrap();
        s.slow.store(30, std::sync::atomic::Ordering::Relaxed);
        // ~24 batches of 24 KB meshes
        let n = 24 * batch / 24_000;
        for _ in 0..n {
            s.push(vec![[1.0; 3]; 1000], vec![]);
        }
        let peak = s.peak_bytes();
        assert!(peak <= (depth + 2) * batch, "{peak} of {batch} x {depth}");
        // the planner did run ahead: the queue was full
        assert!(peak > (depth + 1) * batch, "{peak} of {batch} x {depth}");
        assert_eq!(s.finish().unwrap().offs.len(), n);
    }

    #[test]
    fn spooled_bytes_equal_row_bytes() {
        let mut s = Sink::new(1).unwrap();
        for k in 0..3000 {
            let (p, i) = mesh(k);
            assert_eq!(s.push(p, i), k);
        }
        let sp = s.finish().unwrap();
        assert_eq!(sp.len(), 3000);
        for k in [0, 1, 1499, 2999] {
            let (p, i) = mesh(k);
            let pb: Vec<u8> = p.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
            let ib: Vec<u8> = i.iter().flat_map(|x| x.to_le_bytes()).collect();
            assert_eq!(sp.read(k).unwrap(), (pb, ib), "mesh {k}");
        }
        assert!(sp.read(3000).is_err());
    }

    #[test]
    fn memory_held_does_not_grow_with_the_mesh_count() {
        let held = |n: u32| {
            let mut s = Sink::new(8 << 20).unwrap();
            for k in 0..n {
                let (p, i) = mesh(k);
                s.push(p, i);
            }
            let peak = s.peak_bytes();
            drop(s.finish().unwrap());
            peak
        };
        let (a, b) = (held(20_000), held(80_000));
        // fill levels follow the writer's speed; the bound does not follow the mesh count
        let (batch, depth) = sizing(8 << 20);
        assert!(a.max(b) <= (depth + 2) * batch, "{a} -> {b}");
    }

    /// The child process exits with a sink open: nothing closes it but the system.
    #[test]
    fn a_crash_leaves_no_spool_behind() {
        const NOTE: &str = "DDC_SPOOL_CRASH_NOTE";
        if let Ok(note) = std::env::var(NOTE) {
            let mut s = Sink::new(1).unwrap();
            s.push(mesh(0).0, mesh(0).1);
            std::fs::write(note, s.path.to_str().unwrap()).unwrap();
            std::process::exit(3);
        }
        let note = std::env::temp_dir().join(format!("ddc-spool-note-{}", std::process::id()));
        let module = module_path!().split_once("::").unwrap().1;
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{module}::a_crash_leaves_no_spool_behind"), "--nocapture"])
            .env(NOTE, &note)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(3), "the child must die with its sink open");
        let left = std::fs::read_to_string(&note).unwrap();
        let _ = std::fs::remove_file(&note);
        assert!(!std::path::Path::new(&left).exists(), "{left} stayed after the crash");
    }

    #[test]
    fn the_sweep_removes_only_spools_that_nobody_holds() {
        let d = std::env::temp_dir().join(format!("ddc-spool-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let left = d.join("ddc-mesh-spool-1-2-3.bin");
        // the name of earlier versions
        let old = d.join("ddc-mesh-spool-1-2.bin");
        let others = [
            "ddc-mesh-spool-1-2.bin.bak",
            "ddc-mesh-spool-a-2.bin",
            "ddc-mesh-spool-1.bin",
            "ddc-mesh-spool--2.bin",
            "ddc-mesh-spool-1-2-.bin",
            "ddc-mesh-spool-1-2-3-4.bin",
            "model-1-2.bin",
        ];
        for n in others {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        std::fs::write(&left, b"x").unwrap();
        // Windows: a held file stays. On unix a live spool has no name to find.
        #[cfg(windows)]
        {
            let held = File::open(&left).unwrap();
            assert_eq!(super::sweep(&d), 0);
            assert!(left.exists());
            drop(held);
        }
        std::fs::write(&old, b"x").unwrap();
        assert_eq!(super::sweep(&d), 2);
        assert!(!left.exists() && !old.exists());
        for n in others {
            assert!(d.join(n).exists(), "{n} is not ours");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_earlier_clock_with_a_later_count_is_another_name() {
        let t = 1_700_000_000_000_000_000;
        let mut seen = std::collections::HashSet::new();
        for dt in 0..20 {
            for seq in 0..20 {
                let n = spool_name(7, t + dt, seq);
                assert!(is_spool(&n), "the sweep must know {n}");
                assert!(seen.insert(n.clone()), "{n} came twice");
            }
        }
    }

    #[test]
    fn sinks_opened_at_once_never_share_a_file() {
        let gate = std::sync::Barrier::new(8);
        let open = || {
            gate.wait();
            (0..8).map(|_| Sink::new(1).unwrap()).collect::<Vec<_>>()
        };
        let all: Vec<Sink> = std::thread::scope(|s| {
            let runs: Vec<_> = (0..8).map(|_| s.spawn(open)).collect();
            runs.into_iter().flat_map(|r| r.join().unwrap()).collect()
        });
        let names: std::collections::HashSet<_> = all.iter().map(|s| s.path.clone()).collect();
        assert_eq!(names.len(), 64);
    }

    #[test]
    fn a_dropped_sink_removes_its_file() {
        let mut s = Sink::new(1).unwrap();
        s.push(mesh(0).0, mesh(0).1);
        let p = s.path.clone();
        drop(s);
        assert!(!p.exists());
    }
}
