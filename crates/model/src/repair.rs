// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A project with a stored number that is infinite or not a number: which elements hold one, and a
//! repaired copy without them. The original is only read. No value is ever replaced in a copy that
//! is written: an element with a bad number is left out, any other bad number stays and is listed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, OpenFlags};

use crate::{finite, Error, Model, ProjectError};

/// An element that holds a bad number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Affected {
    pub table: String,
    pub id: i64,
    /// `table.column` of the bad values.
    pub columns: Vec<String>,
    /// A repaired copy leaves this element out.
    pub removable: bool,
}

/// What [`save_repaired_copy`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repair {
    /// Elements left out because they held a bad number.
    pub removed: Vec<(String, i64)>,
    /// Elements that went with them, counted per table (openings of a removed wall).
    pub also_removed: Vec<(String, i64)>,
    /// Bad values the copy still holds.
    pub left: Vec<Affected>,
}

type Remover = fn(&mut Model, i64) -> Result<(), Error>;

/// Tables of elements that can be left out, each with the model's own delete.
const REMOVERS: &[(&str, Remover)] = &[
    // before walls: a removed wall takes its openings along
    ("opening", |m, id| m.delete_opening(id)),
    ("host_opening", |m, id| m.delete_host_opening(id)),
    ("wall_sweep", |m, id| m.delete_wall_sweep(id)),
    ("wall", |m, id| match m.spline_of_wall(id)? {
        Some(s) => m.delete_spline_wall(s),
        None => m.delete_walls(&[id]),
    }),
    ("slab", |m, id| m.delete_slab(id)),
    ("roof", |m, id| m.delete_roof(id)),
    ("ceiling", |m, id| m.delete_ceiling(id)),
    ("col", |m, id| m.delete_column(id)),
    ("beam", |m, id| m.delete_beam(id)),
    ("stair", |m, id| m.delete_stair(id)),
    ("railing", |m, id| m.delete_railing(id)),
    ("ramp", |m, id| m.delete_ramp(id)),
    ("shaft", |m, id| m.delete_shaft(id)),
    ("curtain_wall", |m, id| m.delete_curtain_wall(id)),
    ("room", |m, id| m.delete_room(id)),
    ("room_sep", |m, id| m.delete_room_sep(id)),
    ("comp", |m, id| m.delete_component(id)),
    ("solid", |m, id| m.delete_solid(id)),
    ("mass", |m, id| m.delete_mass(id)),
    ("mesh", |m, id| m.delete_mesh(id)),
    ("freeform", |m, id| m.delete_freeform(id)),
    ("grid", |m, id| m.delete_grid(id)),
    ("ref_plane", |m, id| m.delete_ref_plane(id)),
    ("dim", |m, id| m.delete_dim(id)),
    ("measure", |m, id| m.delete_measure(id)),
    ("topo_pad", |m, id| m.delete_pad(id)),
];

/// Things that go with their host but are never left out on their own; counted for the report.
const HOSTED: &[&str] = &[
    "rebar",
    "tag",
    "anno",
    "panel_system",
    "shell_elem",
    "skylight",
    "soffit",
    "sweep",
];

fn remover(table: &str) -> Option<Remover> {
    REMOVERS.iter().find(|r| r.0 == table).map(|r| r.1)
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// One stored bad value.
struct Bad {
    table: String,
    row: i64,
    column: String,
}

/// Every infinite value, `nan`/`inf` text and NULL where a number is required (how the database
/// stores a NaN). NULL in an optional column means "not set" and cannot be told from a NaN.
fn bad_values(db: &Connection) -> Result<Vec<Bad>, Error> {
    let mut out = Vec::new();
    for (table, columns) in finite::real_tables(db)? {
        let required: Vec<String> = db
            .prepare("SELECT name FROM pragma_table_info(?1) WHERE \"notnull\"")?
            .query_map([&table], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for column in columns {
            let mut cond = finite::bad_number(&column);
            if required.contains(&column) {
                // `typeof`: SQLite may take `IS NULL` of a required column for always false
                cond = format!("{cond} OR typeof({}) = 'null'", quoted(&column));
            }
            let sql = format!("SELECT rowid FROM {} WHERE {cond}", quoted(&table));
            // views and tables without a rowid cannot be scanned, as at open
            let Ok(mut st) = db.prepare(&sql) else {
                continue;
            };
            for row in st.query_map([], |r| r.get(0))? {
                out.push(Bad {
                    table: table.clone(),
                    row: row?,
                    column: column.clone(),
                });
            }
        }
    }
    Ok(out)
}

/// The element a bad value belongs to, and whether it is a reason to leave that element out.
fn element(db: &Connection, b: &Bad) -> (String, i64, bool) {
    if remover(&b.table).is_some() {
        return (b.table.clone(), b.row, true);
    }
    let (table, id) = finite::owner(db, &b.table, b.row);
    // only the points of an outline are the element itself; a computed quantity can be bad because
    // its type is, and removing every element of that type would repair nothing
    let outline = b.table.ends_with("_vertex") || b.table.ends_with("_pt");
    let removable = outline && table != b.table && remover(&table).is_some();
    (table, id, removable)
}

fn affected(db: &Connection) -> Result<Vec<Affected>, Error> {
    let mut by: BTreeMap<(String, i64), (Vec<String>, bool)> = BTreeMap::new();
    for b in bad_values(db)? {
        let (table, id, removable) = element(db, &b);
        let e = by.entry((table, id)).or_default();
        let column = format!("{}.{}", b.table, b.column);
        if !e.0.contains(&column) {
            e.0.push(column);
        }
        e.1 |= removable;
    }
    Ok(by
        .into_iter()
        .map(|((table, id), (columns, removable))| Affected {
            table,
            id,
            columns,
            removable,
        })
        .collect())
}

/// The elements of the project at `path` that hold a bad number. The file is only read.
pub fn affected_elements(path: &Path) -> Result<Vec<Affected>, ProjectError> {
    crate::probe_project(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(affected(&db)?)
}

/// Rows of every table of elements.
fn counts(db: &Connection) -> BTreeMap<&'static str, i64> {
    REMOVERS
        .iter()
        .map(|r| r.0)
        .chain(HOSTED.iter().copied())
        .filter_map(|t| {
            let n = db.query_row(&format!("SELECT count(*) FROM {}", quoted(t)), [], |r| {
                r.get(0)
            });
            n.ok().map(|n| (t, n))
        })
        .collect()
}

fn there(db: &Connection, table: &str, id: i64) -> Result<bool, Error> {
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM {} WHERE rowid = ?1)",
        quoted(table)
    );
    Ok(db.query_row(&sql, [id], |r| r.get(0))?)
}

/// Makes the values of the elements about to be removed readable, so that the model can load
/// them and delete them. Only for those: what stays in the copy keeps its stored values.
fn neutralise(db: &Connection) -> Result<(), Error> {
    for b in bad_values(db)? {
        if element(db, &b).2 {
            let sql = format!(
                "UPDATE {} SET {} = 1.0 WHERE rowid = ?1",
                quoted(&b.table),
                quoted(&b.column)
            );
            db.execute(&sql, [b.row])?;
        }
    }
    Ok(())
}

/// A pin keeps an element from being deleted. On the private copy the pins are set aside for the
/// removals; [`restore_pins`] puts back those of the elements that stay.
fn lift_pins(db: &Connection) -> Result<(), Error> {
    db.execute_batch("CREATE TEMP TABLE repair_pin AS SELECT * FROM el_pin; DELETE FROM el_pin;")?;
    Ok(())
}

fn restore_pins(db: &Connection) -> Result<(), Error> {
    let pins: Vec<(String, i64)> = db
        .prepare("SELECT kind, ref FROM repair_pin")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    db.execute_batch("INSERT INTO el_pin SELECT * FROM repair_pin; DROP TABLE repair_pin;")?;
    for (kind, id) in pins {
        // a kind that is not the name of a table of elements keeps its pin
        if remover(&kind).is_some() && !there(db, &kind, id)? {
            db.execute(
                "DELETE FROM el_pin WHERE kind = ?1 AND ref = ?2",
                rusqlite::params![kind, id],
            )?;
        }
    }
    Ok(())
}

fn missing_required(db: &Connection) -> Result<Option<Bad>, Error> {
    for b in bad_values(db)? {
        let sql = format!(
            "SELECT typeof({}) = 'null' FROM {} WHERE rowid = ?1",
            quoted(&b.column),
            quoted(&b.table)
        );
        if db.query_row(&sql, [b.row], |r| r.get::<_, bool>(0))? {
            return Ok(Some(b));
        }
    }
    Ok(None)
}

fn same_file(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| -> Option<PathBuf> {
        p.canonicalize().ok().or_else(|| {
            let dir = p
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            Some(dir.canonicalize().ok()?.join(p.file_name()?))
        })
    };
    a == b || full(a).is_some_and(|x| full(b) == Some(x))
}

/// The private working copy of one repair; gone with all its files when dropped.
struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        Work(std::env::temp_dir().join(format!("ddc-repair-{}-{n}.ddc", std::process::id())))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        crate::remove_db_files(&self.0);
    }
}

/// Writes to `dst` the project `src` without the elements that hold a bad number. `src` is only
/// read and `dst` must be another file. The copy starts with an empty undo history, which could
/// bring a removed element back with its numbers lost. Any failure writes nothing.
pub fn save_repaired_copy(
    src: &Path,
    dst: &Path,
    on_step: &mut dyn FnMut(u64, u64) -> Result<(), Error>,
) -> Result<Repair, ProjectError> {
    if same_file(src, dst) {
        return Err(Error::Invalid("the repaired copy needs another file name".into()).into());
    }
    crate::probe_project(src)?;
    let work = Work::new();
    crate::project::private_copy(src, &work.0, on_step)?;
    let w = work
        .0
        .to_str()
        .ok_or_else(|| Error::Invalid("non-UTF-8 path".into()))?;
    let list = {
        let db = Connection::open(&work.0)?;
        let list = affected(&db)?;
        neutralise(&db)?;
        list
    };
    // unchecked: the guard of `open` is what this copy is here to satisfy
    let mut m = Model::open_unguarded(w)?;
    let before = counts(m.sql());
    lift_pins(m.sql())?;
    let mut done = Repair::default();
    for (table, delete) in REMOVERS {
        for a in list.iter().filter(|a| a.removable && a.table == *table) {
            // an element removed before may have taken this one along
            if there(m.sql(), table, a.id)? {
                delete(&mut m, a.id).map_err(|e| {
                    Error::Invalid(format!("{table} {} cannot be left out: {e}", a.id))
                })?;
            }
            done.removed.push((a.table.clone(), a.id));
        }
    }
    for (table, n) in counts(m.sql()) {
        let gone = before.get(table).copied().unwrap_or(0) - n;
        let named = done.removed.iter().filter(|r| r.0 == table).count() as i64;
        if gone > named {
            done.also_removed.push((table.to_string(), gone - named));
        }
    }
    restore_pins(m.sql())?;
    m.sql().execute("DELETE FROM op", [])?;
    // the database would refuse the finished copy: say why before writing anything
    if let Some(b) = missing_required(m.sql())? {
        return Err(Error::Invalid(format!(
            "{}.{} of row {} is missing and cannot be left out",
            b.table, b.column, b.row
        ))
        .into());
    }
    done.left = affected(m.sql())?;
    m.save_project_to(dst, on_step)?;
    drop(m);
    Ok(done)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use rusqlite::Connection;

    use super::{affected_elements, save_repaired_copy};
    use crate::{Error, LayerSpec, Model, WallSpec};

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-rep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Two walls apart from each other, a window in each; a file of another program (no stamp).
    fn project(p: &Path) -> (i64, i64) {
        let walls = {
            let mut m = Model::open(":memory:").unwrap();
            let lv = m.add_level("L1", 0.0).unwrap();
            let t = m
                .add_wall_type(
                    "w",
                    &[LayerSpec {
                        material: "brick".into(),
                        thickness: 0.2,
                    }],
                )
                .unwrap();
            let mut wall = |y: f64| {
                let w = m
                    .add_wall(&WallSpec {
                        a: (0.0, y),
                        b: (4.0, y),
                        level: lv,
                        base_offset: 0.0,
                        height: 3.0,
                        wall_type: t,
                        offset0: None,
                    })
                    .unwrap();
                m.sql()
                    .execute(
                        "INSERT INTO opening(wall, along, width, sill, height, kind) VALUES (?1, 2.0, 1.0, 0.9, 1.2, 'window')",
                        [w],
                    )
                    .unwrap();
                w
            };
            let walls = (wall(0.0), wall(10.0));
            m.save_project_to(p, &mut |_, _| Ok(())).unwrap();
            walls
        };
        let db = Connection::open(p).unwrap();
        db.execute("DELETE FROM meta WHERE key IN ('writer_stamp', 'finite_seal', 'content_checksum', 'content_checksum2')", [])
            .unwrap();
        walls
    }

    fn go(_: u64, _: u64) -> Result<(), Error> {
        Ok(())
    }

    fn wall_row(p: &Path, id: i64) -> [f64; 5] {
        let db = Connection::open(p).unwrap();
        db.query_row(
            "SELECT ax, ay, bx, by, height FROM wall WHERE id = ?1",
            [id],
            |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?]),
        )
        .unwrap()
    }

    fn repair_drops_the_bad_wall(tag: &str, poison: &str) {
        let d = dir(tag);
        let (src, dst) = (d.join("a.ddc"), d.join("b.ddc"));
        let (bad, good) = project(&src);
        let kept = wall_row(&src, good);
        Connection::open(&src)
            .unwrap()
            .execute(poison, [bad])
            .unwrap();
        assert!(
            Model::open(src.to_str().unwrap()).is_err(),
            "the guard refuses the file"
        );
        let bytes = std::fs::read(&src).unwrap();

        let found = affected_elements(&src).unwrap();
        let wall = found
            .iter()
            .find(|a| a.table == "wall" && a.id == bad)
            .expect("the wall is named");
        assert!(
            wall.removable && wall.columns.contains(&"wall.bx".to_string()),
            "{wall:?}"
        );

        let done = save_repaired_copy(&src, &dst, &mut go).unwrap();
        assert_eq!(done.removed, vec![("wall".to_string(), bad)]);
        assert_eq!(done.also_removed, vec![("opening".to_string(), 1)]);
        assert!(done.left.is_empty(), "{:?}", done.left);
        assert_eq!(
            std::fs::read(&src).unwrap(),
            bytes,
            "the original is not touched"
        );

        let m = Model::open(dst.to_str().unwrap()).expect("the copy passes the strict guard");
        let n = |t: &str| -> i64 {
            m.sql()
                .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((n("wall"), n("opening"), n("op")), (1, 1, 0));
        drop(m);
        assert_eq!(wall_row(&dst, good), kept, "no other geometry changes");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_repaired_copy_leaves_out_the_wall_with_an_infinite_number() {
        repair_drops_the_bad_wall("inf", "UPDATE wall SET bx = 9e999 WHERE id = ?1");
    }

    #[test]
    fn a_repaired_copy_leaves_out_the_wall_with_a_number_stored_as_nan_text() {
        repair_drops_the_bad_wall("text", "UPDATE wall SET bx = 'NaN' WHERE id = ?1");
    }

    /// A NaN is stored as NULL; in a required column only a file written around the database's
    /// own check can hold one.
    #[test]
    fn a_repaired_copy_leaves_out_the_wall_with_a_missing_required_number() {
        let d = dir("null");
        let (src, dst) = (d.join("a.ddc"), d.join("b.ddc"));
        let (bad, good) = project(&src);
        let schema = |from: &str, to: &str| {
            let db = Connection::open(&src).unwrap();
            db.execute_batch("PRAGMA writable_schema=ON").unwrap();
            let n = db
                .execute(
                    "UPDATE sqlite_master SET sql = replace(sql, ?1, ?2) WHERE name = 'wall'",
                    [from, to],
                )
                .unwrap();
            assert_eq!(n, 1);
        };
        schema("bx REAL NOT NULL", "bx REAL");
        Connection::open(&src)
            .unwrap()
            .execute("UPDATE wall SET bx = NULL WHERE id = ?1", [bad])
            .unwrap();
        schema("bx REAL", "bx REAL NOT NULL");
        let bytes = std::fs::read(&src).unwrap();
        let found = affected_elements(&src).unwrap();
        assert!(
            found
                .iter()
                .any(|a| a.table == "wall" && a.id == bad && a.removable),
            "{found:?}"
        );
        let done = save_repaired_copy(&src, &dst, &mut go).unwrap();
        assert_eq!(done.removed, vec![("wall".to_string(), bad)]);
        assert_eq!(std::fs::read(&src).unwrap(), bytes);
        let m = Model::open(dst.to_str().unwrap()).unwrap();
        let ids: Vec<i64> = m
            .sql()
            .prepare("SELECT id FROM wall")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(ids, vec![good]);
        drop(m);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_bad_number_of_a_type_removes_nothing_and_is_listed_as_left() {
        let d = dir("type");
        let (src, dst) = (d.join("a.ddc"), d.join("b.ddc"));
        project(&src);
        Connection::open(&src)
            .unwrap()
            .execute("UPDATE wall_type_layer SET thickness = 9e999", [])
            .unwrap();
        let found = affected_elements(&src).unwrap();
        assert!(
            !found.is_empty() && found.iter().all(|a| !a.removable),
            "{found:?}"
        );
        let done = save_repaired_copy(&src, &dst, &mut go).unwrap();
        assert!(
            done.removed.is_empty() && done.also_removed.is_empty(),
            "{done:?}"
        );
        assert!(done
            .left
            .iter()
            .any(|a| a.columns.contains(&"wall_type_layer.thickness".to_string())));
        let db = Connection::open(&dst).unwrap();
        let walls: i64 = db
            .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
            .unwrap();
        assert_eq!(walls, 2);
        drop(db);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_pinned_element_is_left_out_and_the_other_pins_stay() {
        let d = dir("pin");
        let (src, dst) = (d.join("a.ddc"), d.join("b.ddc"));
        let (bad, good) = project(&src);
        {
            let db = Connection::open(&src).unwrap();
            for id in [bad, good] {
                db.execute("INSERT INTO el_pin(kind, ref) VALUES ('wall', ?1)", [id])
                    .unwrap();
            }
            db.execute("UPDATE wall SET bx = 9e999 WHERE id = ?1", [bad])
                .unwrap();
        }
        let done = save_repaired_copy(&src, &dst, &mut go).unwrap();
        assert_eq!(done.removed, vec![("wall".to_string(), bad)]);
        let db = Connection::open(&dst).unwrap();
        let pins: Vec<i64> = db
            .prepare("SELECT ref FROM el_pin WHERE kind = 'wall'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(pins, vec![good]);
        drop(db);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_repair_never_writes_over_the_original() {
        let d = dir("same");
        let src = d.join("a.ddc");
        project(&src);
        let bytes = std::fs::read(&src).unwrap();
        assert!(save_repaired_copy(&src, &src, &mut go).is_err());
        assert!(save_repaired_copy(&src, &d.join(".").join("a.ddc"), &mut go).is_err());
        assert_eq!(std::fs::read(&src).unwrap(), bytes);
        let _ = std::fs::remove_dir_all(d);
    }
}
