// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Guard on load: a stored number that is not finite (infinity; NaN is stored as NULL by the
//! database) refuses the whole file and names the table and row.
//!
//! A file saved by this program carries a writer stamp and a seal (`meta`): the seal is written
//! only after a scan found no infinite number, and it binds the stamp to the shape of the file.
//! When both match at open, the scan runs on a second connection after the first frame
//! (`Model::finite_problem`) instead of before it; any other file is scanned before it opens.
//! A save of a model that holds such a number leaves the stamp without a seal. That file opens as
//! a project with the problem reported, so the work saved in it stays reachable; a file without
//! the stamp is refused.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::Error;

/// Meta key of the writer stamp (`ddc <version>`).
pub const WRITER_KEY: &str = "writer_stamp";
/// SQL filter for tests that compare `meta` rows: the writer stamp says who wrote a copy of the
/// file, not what the model holds. The one place that says so for every such dump.
#[doc(hidden)]
pub const META_WITHOUT_STAMP: &str = "key<>'writer_stamp'";
/// Meta key of the seal written by a save after a clean scan.
pub const SEAL_KEY: &str = "finite_seal";
/// A seal slot of the final length, so that filling it in does not grow the file.
const SEAL_BLANK: &str = "0000000000000000";

/// `(table, columns)` of every table that has a REAL column, by name.
fn real_tables(db: &Connection) -> Result<Vec<(String, Vec<String>)>, Error> {
    let tables: Vec<String> = db
        .prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for t in tables {
        let cols: Vec<String> = db
            .prepare(&format!(
                "SELECT name FROM pragma_table_info('{}') WHERE upper(type) IN ('REAL','DOUBLE','FLOAT')",
                t.replace('\'', "''")
            ))?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        if !cols.is_empty() {
            out.push((t, cols));
        }
    }
    Ok(out)
}

/// First `(table, rowid)` that holds an infinite value in a REAL column; `None` when clean.
/// Tables that cannot be scanned (views, no rowid) are skipped.
pub(crate) fn first_non_finite(db: &Connection) -> Result<Option<(String, i64)>, Error> {
    for (t, cols) in real_tables(db)? {
        let sql = format!(
            "SELECT rowid FROM \"{}\" WHERE {} LIMIT 1",
            t.replace('"', "\"\""),
            infinite(&cols)
        );
        match db.query_row(&sql, [], |r| r.get::<_, i64>(0)) {
            Ok(row) => return Ok(Some((t, row))),
            Err(rusqlite::Error::QueryReturnedNoRows) => {}
            Err(_) => {}
        }
    }
    Ok(None)
}

/// SQL condition: one of `cols` holds an infinite number.
fn infinite(cols: &[String]) -> String {
    let cond: Vec<String> = cols
        .iter()
        .map(|c| {
            let c = c.replace('"', "\"\"");
            format!("\"{c}\" = 9e999 OR \"{c}\" = -9e999")
        })
        .collect();
    cond.join(" OR ")
}

/// Whether row `row` of `t` still holds an infinite number.
pub(crate) fn holds(db: &Connection, t: &str, row: i64) -> Result<bool, Error> {
    let Some((_, cols)) = real_tables(db)?.into_iter().find(|x| x.0 == t) else {
        return Ok(false);
    };
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM \"{}\" WHERE rowid = ?1 AND ({}))",
        t.replace('"', "\"\""),
        infinite(&cols)
    );
    Ok(db.query_row(&sql, [row], |r| r.get(0))?)
}

/// The element a row belongs to: a row of `slab_vertex` or `slab_qty` names its slab in the
/// column `slab`. Any other row stands for itself.
pub(crate) fn owner(db: &Connection, t: &str, row: i64) -> (String, i64) {
    let own = || -> Result<Option<(String, i64)>, Error> {
        let cols: Vec<String> = db
            .prepare("SELECT name FROM pragma_table_info(?1)")?
            .query_map([t], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let Some(c) = cols.into_iter().find(|c| t.strip_prefix(c.as_str()).is_some_and(|r| r.starts_with('_'))) else {
            return Ok(None);
        };
        let id = db.query_row(&format!("SELECT \"{c}\" FROM \"{t}\" WHERE rowid = ?1"), [row], |r| r.get(0))?;
        Ok(Some((c, id)))
    };
    own().ok().flatten().unwrap_or_else(|| (t.to_string(), row))
}

pub(crate) fn writer() -> String {
    format!("ddc {}", env!("CARGO_PKG_VERSION"))
}

fn meta(db: &Connection, key: &str) -> Option<String> {
    db.query_row("SELECT CAST(value AS TEXT) FROM meta WHERE key = ?1", [key], |r| r.get(0)).ok()
}

/// Shape of the file in O(tables): writer, page count, schema cookie and the last rowid of every
/// table with REAL columns. Cheap on purpose; the scan that follows the first frame is the
/// check of the values themselves.
fn shape(db: &Connection, who: &str) -> Result<String, Error> {
    let pages: i64 = db.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    let cookie: i64 = db.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
    // the old key first: where it exists an older release saved last and the seal is stale
    let sum: String = meta(db, crate::file::CHECKSUM_KEY)
        .or_else(|| meta(db, crate::file::CHECKSUM_KEY_V2))
        .unwrap_or_default();
    let mut h = crate::ai_plan::fnv1a(format!("seal1|{who}|{sum}|{pages}|{cookie}").as_bytes());
    for (t, _) in real_tables(db)? {
        let last: Option<i64> = db
            .query_row(&format!("SELECT max(rowid) FROM \"{}\"", t.replace('"', "\"\"")), [], |r| r.get(0))
            .unwrap_or(None);
        h = crate::ai_plan::fnv1a_more(h, format!("|{t}={last:?}").as_bytes());
    }
    Ok(format!("{h:016x}"))
}

/// Marks the file as written by this program (no word on its numbers). The stamp and the seal
/// keep rows below zero: a later setting gets the same row in a stamped copy and in its source.
/// `true` if the file was written to.
pub(crate) fn stamp_writer(db: &Connection) -> Result<bool, Error> {
    let n = db.execute(
        "INSERT INTO meta(rowid, key, value) VALUES(-1, ?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE value IS NOT excluded.value",
        [WRITER_KEY, writer().as_str()],
    )?;
    Ok(n > 0)
}

/// The file was written by this program, sealed or not.
pub(crate) fn stamped(db: &Connection) -> bool {
    meta(db, WRITER_KEY).is_some_and(|w| w.starts_with("ddc "))
}

/// The file is a project of this program, so a bad number must not lock its owner out: it has
/// the writer stamp, or (2.1.0 and older wrote none) a checksum that matches its content.
pub(crate) fn own_project(db: &Connection) -> bool {
    use crate::file::CHECKSUM_KEY;
    stamped(db)
        || meta(db, CHECKSUM_KEY).is_some()
            && crate::compare::content_hash_db_legacy(db)
                .is_ok_and(|h| crate::file::stamp_is(db, CHECKSUM_KEY, &format!("{h:016x}")).unwrap_or(false))
}

/// Called by a project save on the finished copy: scans once, and only a clean file gets the
/// seal. A file with an infinite number keeps the writer stamp, by which it opens again.
pub(crate) fn write_seal(db: &Connection) -> Result<(), Error> {
    db.execute("DELETE FROM meta WHERE key IN (?1, ?2)", [WRITER_KEY, SEAL_KEY])?;
    stamp_writer(db)?;
    if first_non_finite(db)?.is_some() {
        return Ok(());
    }
    let who = writer();
    db.execute("INSERT INTO meta(rowid, key, value) VALUES(-2, ?1, ?2)", [SEAL_KEY, SEAL_BLANK])?;
    let seal = shape(db, &who)?;
    db.execute("UPDATE meta SET value = ?2 WHERE key = ?1", [SEAL_KEY, seal.as_str()])?;
    Ok(())
}

/// The file was written by this program (any version) and has not changed shape since.
pub(crate) fn sealed(db: &Connection) -> bool {
    let (Some(who), Some(seal)) = (meta(db, WRITER_KEY), meta(db, SEAL_KEY)) else {
        return false;
    };
    who.starts_with("ddc ") && shape(db, &who).map_or(false, |s| s == seal)
}

#[derive(Default)]
struct Slot {
    done: bool,
    found: Option<(String, i64)>,
    told: bool,
}

/// The scan that runs after the first frame.
#[derive(Default)]
pub(crate) struct Bg {
    slot: Option<Arc<Mutex<Slot>>>,
    scan: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
}

/// The scan gives the file up with the model: a later save must not find it still held.
impl Drop for Bg {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.scan.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
        }
    }
}

impl Bg {
    /// A scan that has already ended with this problem.
    pub(crate) fn found(at: (String, i64)) -> Bg {
        let slot = Slot { done: true, found: Some(at), told: false };
        Bg { slot: Some(Arc::new(Mutex::new(slot))), scan: None }
    }

    /// The reported row was repaired; `next` is what the model still holds.
    pub(crate) fn replace(&self, next: Option<(String, i64)>) {
        if let Some(mut s) = self.slot() {
            s.found = next;
        }
    }

    fn slot(&self) -> Option<std::sync::MutexGuard<'_, Slot>> {
        self.slot.as_ref().map(|s| s.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub(crate) fn pending(&self) -> bool {
        self.slot().is_some_and(|s| !s.done)
    }

    pub(crate) fn problem(&self) -> Option<(String, i64)> {
        self.slot().and_then(|s| s.found.clone())
    }

    /// `true` once, when the scan has ended with a problem: the caller refreshes its list.
    pub(crate) fn news(&self) -> bool {
        self.slot().is_some_and(|mut s| {
            let fresh = s.done && s.found.is_some() && !s.told;
            s.told |= fresh;
            fresh
        })
    }

    pub(crate) fn wait(&self, limit: std::time::Duration) -> Option<(String, i64)> {
        let end = web_time::Instant::now() + limit;
        while self.pending() && web_time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.problem()
    }
}

/// Starts the scan of the file at `path` on its own read-only connection. `None`: no thread
/// could be started (the caller scans before opening instead).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn spawn(path: &str) -> Option<Bg> {
    let slot = Arc::new(Mutex::new(Slot::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let (s, quit, p) = (slot.clone(), stop.clone(), path.to_owned());
    let thread = std::thread::Builder::new()
        .name("ddc-finite".into())
        .spawn(move || {
            let Some(res) = scan(&p, &quit) else { return };
            let mut g = s.lock().unwrap_or_else(|e| e.into_inner());
            g.found = match res {
                Ok(f) => f,
                // row 0: not a table; the text is the reason
                Err(e) => Some((e, 0)),
            };
            g.done = true;
        })
        .ok()?;
    Some(Bg { slot: Some(slot), scan: Some((stop, thread)) })
}

/// `None`: told to stop.
#[cfg(not(target_arch = "wasm32"))]
fn scan(path: &str, stop: &Arc<AtomicBool>) -> Option<Result<Option<(String, i64)>, String>> {
    let once = || -> Result<Option<(String, i64)>, Error> {
        let mut db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // short: a wait in the busy handler cannot be interrupted
        db.busy_timeout(std::time::Duration::from_millis(50))?;
        let quit = stop.clone();
        db.progress_handler(1000, Some(move || quit.load(Ordering::Relaxed)))?;
        first_non_finite(&db)
    };
    let started = web_time::Instant::now();
    loop {
        let res = once();
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        // the editor may hold the file for a moment: retry, then say that the check failed
        if res.is_ok() || started.elapsed() > std::time::Duration::from_secs(40) {
            return Some(res.map_err(|e| e.to_string()));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn spawn(_path: &str) -> Option<Bg> {
    None
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use rusqlite::Connection;
    use web_time::Instant;

    use crate::{Error, LayerSpec, Model, WallSpec};

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ddc-fin-{tag}-{}.ddc", std::process::id()));
        rm(&p);
        p
    }

    fn rm(p: &Path) {
        let s = p.to_str().unwrap();
        for ext in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{s}{ext}"));
        }
    }

    /// A model with one wall, saved by the project save (so it carries the stamp and the seal).
    fn saved(tag: &str, probe_rows: u64) -> PathBuf {
        let work = tmp(&format!("{tag}-w"));
        let dst = tmp(tag);
        {
            let mut m = Model::open(work.to_str().unwrap()).unwrap();
            let lv = m.add_level("L1", 0.0).unwrap();
            let t = m
                .add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }])
                .unwrap();
            m.add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
            if probe_rows > 0 {
                m.sql()
                    .execute_batch(&format!(
                        "CREATE TABLE probe_big(id INTEGER PRIMARY KEY, x REAL, y REAL, z REAL);
                         WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM c WHERE i < {probe_rows})
                         INSERT INTO probe_big(x, y, z) SELECT i*0.5, i*0.25, i*0.125 FROM c;"
                    ))
                    .unwrap();
            }
            m.save_project_to(&dst, &mut |_, _| Ok(())).unwrap();
        }
        rm(&work);
        dst
    }

    fn poison(p: &Path) {
        let db = Connection::open(p).unwrap();
        db.execute("UPDATE wall SET bx = 9e999", []).unwrap();
    }

    #[test]
    fn open_rejects_non_finite_coordinate() {
        let p = tmp("plain");
        let s = p.to_str().unwrap();
        {
            let mut m = Model::open(s).unwrap();
            let lv = m.add_level("L1", 0.0).unwrap();
            let t = m
                .add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }])
                .unwrap();
            m.add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
            m.sql().execute("UPDATE wall SET bx = 9e999", []).unwrap();
        }
        let e = Model::open(s).err().expect("an infinite coordinate must refuse the file");
        match e {
            Error::Corrupt(t) => assert!(t.contains("wall") && t.contains("row"), "{t}"),
            e => panic!("wrong error: {e}"),
        }
        rm(&p);
    }

    #[test]
    fn a_clean_file_opens() {
        let m = Model::open(":memory:").unwrap();
        assert!(super::first_non_finite(m.sql()).unwrap().is_none());
    }

    #[test]
    fn a_save_writes_the_stamp_and_the_seal_and_the_file_opens_without_waiting() {
        let p = saved("seal-ok", 0);
        {
            let db = Connection::open(&p).unwrap();
            assert!(super::sealed(&db), "a saved file must be sealed");
        }
        let m = Model::open(p.to_str().unwrap()).unwrap();
        assert_eq!(m.finite_wait(Duration::from_secs(20)), None);
        assert!(!m.finite_pending());
        drop(m);
        rm(&p);
    }

    #[test]
    fn a_foreign_file_with_an_infinite_number_is_refused_at_open() {
        // no stamp, no seal: the full scan runs before the file opens
        let p = saved("foreign", 0);
        {
            let db = Connection::open(&p).unwrap();
            db.execute("DELETE FROM meta WHERE key IN (?1, ?2)", [super::WRITER_KEY, super::SEAL_KEY])
                .unwrap();
        }
        poison(&p);
        match Model::open(p.to_str().unwrap()).err().expect("must be refused at open") {
            Error::Corrupt(t) => assert!(t.contains("wall") && t.contains("row"), "{t}"),
            e => panic!("wrong error: {e}"),
        }
        rm(&p);
    }

    #[test]
    fn a_file_with_a_forged_seal_is_scanned_up_front() {
        let p = saved("forged", 0);
        {
            let db = Connection::open(&p).unwrap();
            db.execute("UPDATE meta SET value = 'ffffffffffffffff' WHERE key = ?1", [super::SEAL_KEY]).unwrap();
        }
        poison(&p);
        assert!(matches!(Model::open(p.to_str().unwrap()).err(), Some(Error::Corrupt(_))));
        rm(&p);
    }

    #[test]
    fn a_stamped_file_opens_and_the_background_check_reports_the_infinite_number() {
        // an in-place edit keeps the shape: the seal holds, the scan after the first frame finds it
        let p = saved("ours", 0);
        poison(&p);
        let m = Model::open(p.to_str().unwrap()).expect("a sealed file opens before the scan");
        let (t, row) = m.finite_wait(Duration::from_secs(20)).expect("the background scan must report it");
        assert_eq!(t, "wall");
        assert!(row > 0);
        assert!(m.finite_news(), "the list is told once");
        assert!(!m.finite_news());
        assert!(m.finite_problem().is_some(), "the problem stays reportable");
        drop(m);
        rm(&p);
    }

    #[test]
    fn a_new_model_is_stamped_so_its_first_save_copies_once() {
        // a snapshot copies a second time exactly when this adds the stamp to the first copy
        let m = Model::open(":memory:").unwrap();
        assert!(!super::stamp_writer(m.sql()).unwrap(), "in memory");
        let p = tmp("new-stamped");
        let m = Model::open(p.to_str().unwrap()).unwrap();
        assert!(!super::stamp_writer(m.sql()).unwrap(), "on disk");
        drop(m);
        rm(&p);
    }

    #[test]
    fn the_stamp_takes_no_row_number_of_the_model() {
        // the assistant's Apply names a new setting by its row: in the copy and in the model alike
        let live = Model::open(":memory:").unwrap();
        let copy = Model::from_bytes(&live.to_bytes().unwrap()).unwrap();
        let add = |m: &Model| {
            m.sql().execute("INSERT INTO meta(key, value) VALUES('grid', '7')", []).unwrap();
            m.sql().last_insert_rowid()
        };
        assert_eq!(add(&copy), add(&live));
    }

    #[test]
    fn a_dropped_model_leaves_the_file_to_the_next_save() {
        let p = saved("dropped", 200_000);
        let work = tmp("dropped-w");
        for _ in 0..3 {
            drop(Model::open(p.to_str().unwrap()).unwrap());
            let mut log = p.clone().into_os_string();
            log.push("-wal");
            assert!(!Path::new(&log).exists(), "the scan still holds the file");
        }
        let m = Model::open(work.to_str().unwrap()).unwrap();
        m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        drop(m);
        rm(&work);
        rm(&p);
    }

    #[test]
    fn a_save_of_a_file_with_an_infinite_number_writes_no_seal() {
        let work = tmp("noseal-w");
        let dst = tmp("noseal");
        {
            let m = Model::open(work.to_str().unwrap()).unwrap();
            m.sql().execute_batch("CREATE TABLE probe_inf(x REAL); INSERT INTO probe_inf VALUES (9e999);").unwrap();
            m.save_project_to(&dst, &mut |_, _| Ok(())).unwrap();
        }
        rm(&work);
        let db = Connection::open(&dst).unwrap();
        assert!(!super::sealed(&db));
        drop(db);
        assert!(Model::open(dst.to_str().unwrap()).is_err());
        rm(&dst);
    }

    fn open_copy_of(p: &Path, work: &Path) -> Result<Model, crate::ProjectError> {
        rm(work);
        crate::open_project_copy(p, work, false, &mut |_, _| Ok(())).map(|o| o.model)
    }

    #[test]
    fn a_project_with_an_infinite_number_opens_again_after_an_edit_and_a_save() {
        let p = saved("again", 0);
        poison(&p);
        let work = tmp("again-w");
        {
            let m = open_copy_of(&p, &work).expect("a sealed file opens");
            assert_eq!(m.finite_wait(Duration::from_secs(20)).map(|f| f.0).as_deref(), Some("wall"));
            m.sql().execute("UPDATE level SET name = 'Edited'", []).unwrap();
            m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        }
        let level = |m: &Model| -> String {
            m.sql().query_row("SELECT name FROM level", [], |r| r.get(0)).unwrap()
        };
        {
            let m = open_copy_of(&p, &work).expect("the saved file must open again");
            assert_eq!(level(&m), "Edited");
            assert!(!m.finite_pending(), "an unsealed file is scanned before it opens");
            assert!(m.finite_news(), "and the problem is told");
            let (t, id) = m.finite_problem().expect("the element with the bad number is named");
            let wall: i64 = m.sql().query_row("SELECT id FROM wall", [], |r| r.get(0)).unwrap();
            assert_eq!((t.as_str(), id), ("wall", wall));
        }
        rm(&work);
        rm(&p);
    }

    #[test]
    fn a_repaired_number_is_no_longer_reported_and_the_next_save_seals() {
        let (p, work) = (tmp("repair"), tmp("repair-w"));
        {
            let m = Model::open(":memory:").unwrap();
            m.sql().execute_batch("CREATE TABLE probe_inf(x REAL); INSERT INTO probe_inf VALUES (9e999);").unwrap();
            m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        }
        {
            let m = open_copy_of(&p, &work).expect("a saved file opens");
            assert_eq!(m.finite_problem(), Some(("probe_inf".into(), 1)));
            m.sql().execute("UPDATE probe_inf SET x = 4", []).unwrap();
            assert_eq!(m.finite_problem(), None);
            m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        }
        assert!(super::sealed(&Connection::open(&p).unwrap()));
        rm(&work);
        rm(&p);
    }

    /// The model of a session that never came from a file: its autosave opens as well.
    #[test]
    fn an_autosave_with_an_infinite_number_opens() {
        let (src, name, work) = (tmp("auto-s"), tmp("auto"), tmp("auto-w"));
        let snap = {
            let m = Model::open(src.to_str().unwrap()).unwrap();
            m.sql().execute_batch("CREATE TABLE probe_inf(x REAL); INSERT INTO probe_inf VALUES (9e999);").unwrap();
            m.autosave_as(&name, 1).unwrap()
        };
        let m = open_copy_of(&snap, &work).expect("the autosave must open");
        assert_eq!(m.finite_problem(), Some(("probe_inf".into(), 1)));
        drop(m);
        let m = Model::open_snapshot(&snap, &work).expect("and so must the recovery copy");
        drop(m);
        // the working file a dead session left behind
        rm(&src);
        {
            let m = Model::open_working(src.to_str().unwrap()).unwrap();
            m.sql().execute_batch("CREATE TABLE probe_inf(x REAL); INSERT INTO probe_inf VALUES (9e999);").unwrap();
        }
        rm(&work);
        let m = Model::open_snapshot(&src, &work).expect("the left working file must open");
        assert_eq!(m.finite_problem(), Some(("probe_inf".into(), 1)));
        drop(m);
        for p in [&src, &work, &snap] {
            rm(p);
        }
    }

    /// The browser saves and opens bytes.
    #[test]
    fn saved_bytes_with_an_infinite_number_open() {
        let m = Model::open(":memory:").unwrap();
        m.sql().execute_batch("CREATE TABLE probe_inf(x REAL); INSERT INTO probe_inf VALUES (9e999);").unwrap();
        let back = Model::from_bytes(&m.to_bytes().unwrap()).expect("saved bytes must open");
        assert_eq!(back.finite_problem(), Some(("probe_inf".into(), 1)));
        // without the stamp it is a foreign file
        m.sql().execute("DELETE FROM meta WHERE key = ?1", [super::WRITER_KEY]).unwrap();
        let mut db = m.worker_copy().unwrap().0;
        let raw = db.serialize(rusqlite::MAIN_DB).unwrap().to_vec();
        assert!(matches!(Model::from_bytes(&raw).err(), Some(Error::Corrupt(_))));
    }

    #[test]
    fn a_bad_corner_is_reported_as_its_slab() {
        let m = Model::open(":memory:").unwrap();
        m.sql().execute("INSERT INTO slab_vertex(slab, ring, idx, x, y) VALUES (7, 0, 0, 9e999, 0)", []).unwrap();
        let (t, row) = super::first_non_finite(m.sql()).unwrap().unwrap();
        assert_eq!(t, "slab_vertex");
        assert!(super::holds(m.sql(), &t, row).unwrap());
        assert_eq!(super::owner(m.sql(), &t, row), ("slab".to_string(), 7));
        assert_eq!(super::owner(m.sql(), "wall", 3), ("wall".to_string(), 3));
    }

    /// The fast path rests on the backup keeping `schema_version` and the page count.
    #[test]
    fn the_working_copy_of_a_saved_file_is_sealed() {
        let (p, work) = (saved("copy", 0), tmp("copy-open"));
        let m = open_copy_of(&p, &work).unwrap();
        // for a clean file only the sealed path starts a scan
        assert!(m.finite_bg.slot.is_some(), "open_project_copy must take the fast path");
        assert_eq!(m.finite_wait(Duration::from_secs(20)), None);
        drop(m);
        rm(&work);
        rm(&p);
    }

    #[test]
    fn a_file_changed_by_another_program_after_the_seal_is_not_trusted() {
        let p = saved("changed", 0);
        let db = Connection::open(&p).unwrap();
        let v2 = super::meta(&db, crate::file::CHECKSUM_KEY_V2).expect("a save writes it");
        let set = |key: &str, value: &str| {
            db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)", [key, value]).unwrap();
        };
        set(crate::file::CHECKSUM_KEY_V2, "another");
        assert!(!super::sealed(&db), "the seal binds the checksum of the save");
        set(crate::file::CHECKSUM_KEY_V2, &v2);
        assert!(super::sealed(&db));
        // 2.0.x saves over it: copies all of meta and adds its own checksum
        set(crate::file::CHECKSUM_KEY, "of an older release");
        assert!(!super::sealed(&db), "the older release saved last");
        db.execute("UPDATE wall SET bx = 9e999", []).unwrap();
        drop(db);
        assert!(matches!(Model::open(p.to_str().unwrap()).err(), Some(Error::Corrupt(_))), "scanned up front");
        rm(&p);
    }

    /// Makes a saved file look like one of 2.0.x: the text checksum, no stamp, no seal.
    fn as_2_0(p: &Path) {
        let db = Connection::open(p).unwrap();
        db.execute(
            "DELETE FROM meta WHERE key IN (?1, ?2, ?3)",
            [super::WRITER_KEY, super::SEAL_KEY, crate::file::CHECKSUM_KEY_V2],
        )
        .unwrap();
        let sum = format!("{:016x}", crate::compare::content_hash_db_legacy(&db).unwrap());
        db.execute("INSERT INTO meta(key, value) VALUES(?1, ?2)", [crate::file::CHECKSUM_KEY, sum.as_str()])
            .unwrap();
    }

    #[test]
    fn a_file_of_an_older_version_opens_and_verifies_and_the_next_save_seals_it() {
        let (p, work) = (saved("older", 0), tmp("older-open"));
        as_2_0(&p);
        assert_eq!(crate::file::verify_file(&p).unwrap(), crate::Verified::Ok);
        let m = open_copy_of(&p, &work).expect("an older file opens");
        assert!(m.finite_bg.slot.is_none(), "scanned before it opened, and clean");
        m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        assert_eq!(crate::file::verify_file(&p).unwrap(), crate::Verified::Ok);
        let db = Connection::open(&p).unwrap();
        assert!(super::sealed(&db));
        assert!(super::meta(&db, crate::file::CHECKSUM_KEY).is_none());
        drop((db, m));
        rm(&work);
        rm(&p);
    }

    #[test]
    fn a_project_from_an_older_version_copies_once_per_autosave() {
        let (p, work) = (saved("oldstamp", 0), tmp("oldstamp-open"));
        let opened = |p: &Path| {
            let m = open_copy_of(p, &work).expect("opens");
            // each model numbers its changes from a base of its own
            (m.change_head() & ((1 << 40) - 1), m.sql().total_changes(), m)
        };
        let (head, changes, m) = opened(&p);
        drop(m);
        Connection::open(&p)
            .unwrap()
            .execute("UPDATE meta SET value = 'ddc 0.0.1' WHERE key = ?1", [super::WRITER_KEY])
            .unwrap();
        let before = std::fs::read(&p).unwrap();
        let older = opened(&p);
        assert_eq!((older.0, older.1), (head, changes), "not marked as changed");
        assert_eq!(std::fs::read(&p).unwrap(), before, "the user's file is untouched");
        // an autosave copies a second time exactly when this has something to write
        for n in 0..2 {
            assert!(!super::stamp_writer(older.2.sql()).unwrap(), "autosave {n}");
            older.2.autosave_as(&p, 3).unwrap();
        }
        let snap = older.2.autosave_as(&p, 1).unwrap();
        assert_eq!(super::meta(&Connection::open(&snap).unwrap(), super::WRITER_KEY), Some(super::writer()));
        let _ = std::fs::remove_file(snap);
        drop(older);
        rm(&work);
        rm(&p);
    }

    /// The states the temporary file of a save goes through, in the order of `stamp_checksum`.
    #[test]
    fn a_crash_between_the_steps_of_a_save_leaves_a_file_that_opens() {
        let (p, work) = (saved("crash", 0), tmp("crash-open"));
        as_2_0(&p);
        let v2 = crate::compare::content_hash_db(&Connection::open(&p).unwrap()).unwrap();
        let steps = [
            format!("INSERT INTO meta(key, value) VALUES('{}', '{v2:016x}')", crate::file::CHECKSUM_KEY_V2),
            format!("DELETE FROM meta WHERE key = '{}'", crate::file::CHECKSUM_KEY),
            format!("INSERT INTO meta(key, value) VALUES('{}', 'ddc 0')", super::WRITER_KEY),
            format!("INSERT INTO meta(key, value) VALUES('{}', '{}')", super::SEAL_KEY, super::SEAL_BLANK),
        ];
        for step in &steps {
            Connection::open(&p).unwrap().execute(step, []).unwrap();
            assert!(!super::sealed(&Connection::open(&p).unwrap()), "no seal before the end: {step}");
            // with both keys the old one wins, and it counts the new key: only the temporary file is so
            if step != &steps[0] {
                assert_eq!(crate::file::verify_file(&p).unwrap(), crate::Verified::Ok, "{step}");
            }
            drop(open_copy_of(&p, &work).unwrap_or_else(|e| panic!("after {step}: {e}")));
        }
        rm(&work);
        rm(&p);
    }

    /// 2.1.0 and older wrote no writer stamp: their checksum says the file is a project of ours.
    #[test]
    fn an_older_project_with_an_infinite_number_opens_with_the_warning_and_saves() {
        let (p, work) = (saved("old-inf", 0), tmp("old-inf-open"));
        poison(&p);
        as_2_0(&p);
        let bytes = std::fs::read(&p).unwrap();
        let back = Model::from_bytes(&bytes).expect("and so do its bytes");
        assert_eq!(back.finite_problem().map(|f| f.0).as_deref(), Some("wall"));
        {
            let m = open_copy_of(&p, &work).expect("the owner is not locked out");
            assert!(m.finite_news(), "the warning is told");
            let wall: i64 = m.sql().query_row("SELECT id FROM wall", [], |r| r.get(0)).unwrap();
            assert_eq!(m.finite_problem(), Some(("wall".to_string(), wall)));
            m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        }
        assert_eq!(crate::file::verify_file(&p).unwrap(), crate::Verified::Ok);
        let m = open_copy_of(&p, &work).expect("the saved file opens again");
        assert!(m.finite_problem().is_some());
        drop(m);
        rm(&work);
        rm(&p);
    }

    #[test]
    fn an_older_checksum_that_does_not_match_opens_nothing_more() {
        let (p, work) = (saved("old-bad", 0), tmp("old-bad-open"));
        as_2_0(&p);
        // after the checksum: not what an older release saved
        poison(&p);
        assert!(open_copy_of(&p, &work).is_err());
        assert!(matches!(Model::from_bytes(&std::fs::read(&p).unwrap()).err(), Some(Error::Corrupt(_))));
        rm(&work);
        rm(&p);
    }

    /// Open time of a generated big model: the old path ran the page check and the scan before
    /// the first frame; a sealed file runs only the page check.
    #[test]
    fn a_sealed_big_model_opens_faster_than_one_that_needs_both_scans() {
        let sealed = saved("big", 1_500_000);
        let foreign = tmp("big-foreign");
        std::fs::copy(&sealed, &foreign).unwrap();
        {
            let db = Connection::open(&foreign).unwrap();
            db.execute("DELETE FROM meta WHERE key IN (?1, ?2)", [super::WRITER_KEY, super::SEAL_KEY])
                .unwrap();
        }
        // every run opens a fresh copy: an open changes the file
        let time = |src: &Path, tag: &str| -> Duration {
            (0..3)
                .map(|i| {
                    let c = tmp(&format!("{tag}{i}"));
                    std::fs::copy(src, &c).unwrap();
                    let t = Instant::now();
                    let m = Model::open(c.to_str().unwrap()).unwrap();
                    let d = t.elapsed();
                    // the file is clean either way
                    assert_eq!(m.finite_wait(Duration::from_secs(60)), None);
                    drop(m);
                    rm(&c);
                    d
                })
                .min()
                .unwrap()
        };
        let fast = time(&sealed, "fast");
        let slow = time(&foreign, "slow");
        eprintln!("open of 1.5M rows: sealed {fast:?}, both scans {slow:?}");
        assert!(fast < slow.mul_f64(0.9), "sealed {fast:?} is not faster than both scans {slow:?}");
        rm(&sealed);
        rm(&foreign);
    }

    /// Probe, not for main: every sample of the open time goes to the log.
    #[test]
    fn seal_probe() {
        use std::io::Write as _;
        let say = |s: String| {
            let _ = writeln!(std::io::stderr(), "SEAL-PROBE {s}");
        };
        let ms = |d: Duration| (d.as_secs_f64() * 1e4).round() / 10.0;
        let foreign_of = |sealed: &Path, tag: &str| {
            let f = tmp(tag);
            std::fs::copy(sealed, &f).unwrap();
            Connection::open(&f)
                .unwrap()
                .execute("DELETE FROM meta WHERE key IN (?1, ?2)", [super::WRITER_KEY, super::SEAL_KEY])
                .unwrap();
            f
        };
        let one = |src: &Path, sync: bool| -> f64 {
            let c = tmp("probe-c");
            std::fs::copy(src, &c).unwrap();
            if sync {
                std::fs::OpenOptions::new().write(true).open(&c).unwrap().sync_all().unwrap();
            }
            let t = Instant::now();
            let m = Model::open(c.to_str().unwrap()).unwrap();
            let d = t.elapsed();
            assert_eq!(m.finite_wait(Duration::from_secs(60)), None);
            drop(m);
            rm(&c);
            ms(d)
        };
        let t = Instant::now();
        let three = saved("probe-3", 1_500_000);
        say(format!("fixture three columns {} ms, {} bytes", ms(t.elapsed()), std::fs::metadata(&three).unwrap().len()));
        // the columns of the table `wall`
        let t = Instant::now();
        let (work, seven) = (tmp("probe-7w"), tmp("probe-7"));
        {
            let m = Model::open(work.to_str().unwrap()).unwrap();
            m.sql()
                .execute_batch(
                    "CREATE TABLE probe_big(id INTEGER PRIMARY KEY, level INTEGER NOT NULL, wtype INTEGER NOT NULL,
                       ax REAL NOT NULL, ay REAL NOT NULL, bx REAL NOT NULL, by REAL NOT NULL,
                       base_offset REAL NOT NULL, height REAL NOT NULL, offset0 REAL);
                     WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM c WHERE i < 800000)
                     INSERT INTO probe_big SELECT i, i%9, i%5, i*0.51, i*0.27, i*0.51+4.2, i*0.27, 0.1, 2.8, -0.15 FROM c;",
                )
                .unwrap();
            m.save_project_to(&seven, &mut |_, _| Ok(())).unwrap();
        }
        rm(&work);
        say(format!("fixture seven columns {} ms, {} bytes", ms(t.elapsed()), std::fs::metadata(&seven).unwrap().len()));
        for (name, sealed) in [("three", &three), ("seven", &seven)] {
            let foreign = foreign_of(sealed, "probe-f");
            {
                let db = Connection::open(&foreign).unwrap();
                for _ in 0..3 {
                    let t = Instant::now();
                    crate::file::quick(&db).unwrap();
                    let q = t.elapsed();
                    let t = Instant::now();
                    assert!(super::first_non_finite(&db).unwrap().is_none());
                    say(format!("{name} parts quick {} scan {}", ms(q), ms(t.elapsed())));
                }
            }
            if name == "three" {
                for _ in 0..4 {
                    let a: Vec<f64> = (0..3).map(|_| one(sealed, false)).collect();
                    let b: Vec<f64> = (0..3).map(|_| one(&foreign, false)).collect();
                    say(format!("{name} old sealed {a:?} both {b:?}"));
                }
            }
            for sync in [false, true] {
                let mut s = [vec![], vec![], vec![]];
                for i in 0..12 {
                    for k in 0..3 {
                        // the order turns, so no side always runs first
                        let k = (i + k) % 3;
                        s[k].push(one(if k == 0 { sealed } else { &foreign }, sync));
                    }
                }
                say(format!("{name} turns sync {sync} sealed {:?} both {:?} both again {:?}", s[0], s[1], s[2]));
            }
            rm(&foreign);
        }
        rm(&three);
        rm(&seven);
    }
}
