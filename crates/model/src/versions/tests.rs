// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Version history: kept on a changed save only, thinned by age, count and size, compared and
//! restored through the same functions the editor and the assistant use.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::{compare_versions, DiffKind, LayerSpec, Model, WallSpec};

static NEXT: AtomicU64 = AtomicU64::new(0);
const NOW: i64 = 1_800_000_000_000;
const H: i64 = 3_600_000;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ddc-versions-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A working model with one level and one wall type, saved to `project`.
fn project(d: &Dir) -> (Model, PathBuf, i64, i64) {
    let mut m = Model::open(d.0.join("work.ddc").to_str().unwrap()).unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let t = m
        .add_wall_type("brick", &[LayerSpec { material: "brick".into(), thickness: 0.2 }])
        .unwrap();
    let p = d.0.join("house.ddc");
    save(&m, &p);
    (m, p, level, t)
}

fn save(m: &Model, p: &Path) {
    m.save_project_to(p, &mut |_, _| Ok(())).unwrap();
}

fn wall(m: &mut Model, y: f64, level: i64, t: i64) -> i64 {
    m.add_wall(&WallSpec {
        a: (0.0, y),
        b: (6.0, y),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: t,
        offset0: None,
    })
    .unwrap()
}

fn v(name: &str, at_ms: i64, bytes: u64) -> Version {
    Version { path: PathBuf::from(name), at_ms, hash: None, bytes, note: None }
}

#[test]
fn a_save_keeps_a_version_and_an_unchanged_save_keeps_none() {
    let d = Dir::new();
    let (mut m, p, level, t) = project(&d);
    let first = record(&p, NOW, &Keep::default()).unwrap();
    let kept = first.added.expect("the first save is kept");
    assert!(kept.path.starts_with(versions_dir(&p)) && kept.path.is_file());
    assert!(kept.path.parent().unwrap().parent().unwrap().ends_with(BACKUP_DIR));
    assert_eq!(kept.hash, Some(m.content_hash().unwrap()), "the hash is the model's own");
    // the same content saved again: no second copy
    save(&m, &p);
    assert_eq!(record(&p, NOW + 1000, &Keep::default()).unwrap(), Recorded::default());
    assert_eq!(list(&p).unwrap().len(), 1);
    wall(&mut m, 0.0, level, t);
    save(&m, &p);
    let next = record(&p, NOW + 2000, &Keep::default()).unwrap().added.expect("a change is kept");
    let all = list(&p).unwrap();
    assert_eq!(all.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![NOW + 2000, NOW]);
    assert_eq!(all[0], next);
    assert!(all.iter().all(|x| x.bytes > 0));
    // no temp file is left beside the versions
    let names: Vec<String> = fs::read_dir(versions_dir(&p))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[test]
fn an_unchanged_save_after_an_update_keeps_no_second_copy_of_an_old_version() {
    let d = Dir::new();
    let (mut m, p, level, t) = project(&d);
    let new = record(&p, NOW, &Keep::default()).unwrap().added.unwrap();
    // the version as an older release kept it: text hash in the name, its own stamp inside
    let db = Connection::open(&new.path).unwrap();
    let text = crate::compare::text_hash(&db, crate::compare::content_meta_key).unwrap();
    db.execute("DELETE FROM meta WHERE key = ?1", [crate::file::CHECKSUM_KEY_V2]).unwrap();
    db.execute("INSERT INTO meta(key, value) VALUES(?1, 'x')", [crate::file::CHECKSUM_KEY]).unwrap();
    drop(db);
    fs::rename(&new.path, versions_dir(&p).join(name_of(NOW, Some(text)))).unwrap();
    save(&m, &p);
    assert_eq!(record(&p, NOW + 1000, &Keep::default()).unwrap(), Recorded::default());
    wall(&mut m, 0.0, level, t);
    save(&m, &p);
    assert!(record(&p, NOW + 2000, &Keep::default()).unwrap().added.is_some(), "a change is kept");
}

#[test]
fn thinning_keeps_the_last_day_then_one_a_day_within_the_caps() {
    let k = Keep::default();
    let list = vec![
        v("now", NOW, 10),
        v("2h", NOW - 2 * H, 10),
        v("23h", NOW - 23 * H, 10),
        v("day1_new", NOW - 25 * H, 10),
        v("day1_old", NOW - 40 * H, 10),
        v("day2", NOW - 50 * H, 10),
        v("day30", NOW - 30 * 24 * H - H, 10),
        v("day31", NOW - 31 * 24 * H - H, 10),
    ];
    let mut gone = thin(&list, NOW, &k);
    gone.sort();
    assert_eq!(gone, vec![PathBuf::from("day1_old"), PathBuf::from("day31")]);
    // the count cap drops the oldest kept ones
    let few = Keep { max_count: 3, ..k };
    let gone = thin(&list, NOW, &few);
    for keep in ["now", "2h", "23h"] {
        assert!(!gone.contains(&PathBuf::from(keep)), "{keep}");
    }
    assert_eq!(gone.len(), list.len() - 3);
    // the size cap too, but the newest always stays
    let small = Keep { max_bytes: 25, ..k };
    let gone = thin(&list, NOW, &small);
    assert_eq!(gone.len(), list.len() - 2, "{gone:?}");
    assert!(!gone.contains(&PathBuf::from("now")) && !gone.contains(&PathBuf::from("2h")));
    let tiny = Keep { max_bytes: 1, ..k };
    let one = thin(&[v("old", NOW - 90 * 24 * H, 50)], NOW, &tiny);
    assert!(one.is_empty(), "the only version is never dropped");
    // a version from the future (clock moved back) counts as new, not as old
    assert!(thin(&[v("a", NOW, 1), v("b", NOW + H, 1)], NOW, &k).is_empty());
}

#[test]
fn record_thins_on_disk() {
    let d = Dir::new();
    let (mut m, p, level, t) = project(&d);
    let keep = Keep { max_count: 2, ..Keep::default() };
    for i in 0..4 {
        wall(&mut m, f64::from(i) * 3.0, level, t);
        save(&m, &p);
        record(&p, NOW + i64::from(i) * 1000, &keep).unwrap();
    }
    let all = list(&p).unwrap();
    assert_eq!(all.iter().map(|x| x.at_ms).collect::<Vec<_>>(), vec![NOW + 3000, NOW + 2000]);
}

#[test]
fn two_versions_compare_with_the_changed_element() {
    let d = Dir::new();
    let (mut m, p, level, t) = project(&d);
    let older = record(&p, NOW, &Keep::default()).unwrap().added.unwrap();
    let w = wall(&mut m, 5.0, level, t);
    save(&m, &p);
    let newer = record(&p, NOW + 1000, &Keep::default()).unwrap().added.unwrap();
    let diff = compare_versions(&newer.path, &older.path, &d.0.join("cmp")).unwrap();
    let e = diff.elements.iter().find(|e| e.table == "wall").expect("the new wall is listed");
    assert_eq!((e.id, e.kind), (w, DiffKind::HereOnly), "{:?}", diff.elements);
    assert!(e.spot.is_some(), "the changed wall has its plan place");
    // the other way round it is the removed one; neither file was written
    let back = compare_versions(&older.path, &newer.path, &d.0.join("cmp2")).unwrap();
    let e = back.elements.iter().find(|e| e.table == "wall").expect("listed both ways");
    assert_eq!(e.kind, DiffKind::ThereOnly);
    assert_eq!(file_hash(&newer.path).unwrap(), newer.hash.unwrap());
    let rows = crate::table_rows(&newer.path).unwrap();
    assert!(rows.contains(&("wall".to_string(), 1)), "{rows:?}");
    assert!(!crate::table_rows(&older.path).unwrap().iter().any(|r| r.0 == "wall"));
}

#[test]
fn restore_keeps_the_current_file_first_so_it_can_be_undone() {
    let d = Dir::new();
    let (mut m, p, level, t) = project(&d);
    let empty = record(&p, NOW, &Keep::default()).unwrap().added.unwrap();
    wall(&mut m, 0.0, level, t);
    save(&m, &p);
    let one_wall = file_hash(&p).unwrap();
    let kept = restore(&p, &empty.path, NOW + 5000, &Keep::default()).unwrap();
    assert_eq!(kept.hash, Some(one_wall), "the file before the restore is a version now");
    assert_eq!(file_hash(&p).unwrap(), empty.hash.unwrap(), "the project holds the version");
    assert!(empty.path.is_file(), "the restored version stays");
    // restoring the kept one brings the wall back
    restore(&p, &kept.path, NOW + 6000, &Keep::default()).unwrap();
    assert_eq!(file_hash(&p).unwrap(), one_wall);
    assert_eq!(list(&p).unwrap().len(), 3);
    // only a version of this project can be restored
    let stray = d.0.join("other.ddc");
    fs::copy(&p, &stray).unwrap();
    let e = restore(&p, &stray, NOW + 7000, &Keep::default()).unwrap_err().to_string();
    assert!(e.contains("is not a kept version of"), "{e}");
}

#[test]
fn a_refused_folder_is_named_in_words() {
    let dir = Path::new("/projects/house");
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let t = refusal(dir, &denied);
    assert!(t.contains("is read-only") && t.contains("house") && t.contains("Save the project to a folder"), "{t}");
    let full = refusal(dir, &std::io::Error::from(std::io::ErrorKind::StorageFull));
    assert!(full.contains("is full"), "{full}");
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_gives_a_reason_and_keeps_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let d = Dir::new();
    let (_m, p, _, _) = project(&d);
    let ro = fs::Permissions::from_mode(0o555);
    fs::set_permissions(&d.0, ro).unwrap();
    let why = blocked(&p);
    let rec = record(&p, NOW, &Keep::default());
    fs::set_permissions(&d.0, fs::Permissions::from_mode(0o755)).unwrap();
    let why = why.expect("a read-only folder is named");
    assert!(why.contains("is read-only"), "{why}");
    let e = rec.unwrap_err().to_string();
    assert!(e.contains("is read-only"), "{e}");
    assert!(blocked(&p).is_none(), "writable again");
}

fn note(name: &str) -> Note {
    Note { name: name.into(), author: "  A. Author ".into(), message: "issued for tender".into() }
}

#[test]
fn a_named_snapshot_keeps_its_note_and_survives_thinning() {
    let d = Dir::new();
    let (mut m, p, level, t) = project(&d);
    let named = snapshot(&p, NOW - 40 * 24 * H, &note(" Tender set "), &Keep::default()).unwrap();
    let n = named.note.clone().unwrap();
    assert_eq!((n.name.as_str(), n.author.as_str()), ("Tender set", "A. Author"), "trimmed");
    // the same content again: the newest is already named, so a second copy is kept
    let again = snapshot(&p, NOW - 40 * 24 * H + 1, &note("Again"), &Keep::default()).unwrap();
    assert_ne!(again.path, named.path);
    wall(&mut m, 1.0, level, t);
    save(&m, &p);
    let keep = Keep { max_count: 1, max_bytes: 1, ..Keep::default() };
    record(&p, NOW, &keep).unwrap();
    let all = list(&p).unwrap();
    assert_eq!(all.len(), 3, "named snapshots outlive age, count and size caps: {all:?}");
    let listed = all.iter().find(|v| v.path == named.path).unwrap();
    assert_eq!(listed.note.as_ref().unwrap().message, "issued for tender");
    // an automatic version of unchanged content is named instead of copied
    let newest = all[0].clone();
    assert!(newest.note.is_none());
    let same = snapshot(&p, NOW + 1, &note("Wall added"), &keep).unwrap();
    assert_eq!(same.path, newest.path);
    assert_eq!(list(&p).unwrap().len(), 3);
}

#[test]
fn a_note_needs_a_name_and_fits_the_caps() {
    let d = Dir::new();
    let (_m, p, _, _) = project(&d);
    let e = snapshot(&p, NOW, &note("   "), &Keep::default()).unwrap_err().to_string();
    assert!(e.contains("needs a name"), "{e}");
    let long = note(&"x".repeat(NAME_MAX + 1));
    assert!(snapshot(&p, NOW, &long, &Keep::default()).is_err());
    assert!(list(&p).unwrap().is_empty(), "a refused snapshot keeps nothing");
    let v = record(&p, NOW, &Keep::default()).unwrap().added.unwrap();
    let r = set_note(&p, &v.path, &note("Renamed")).unwrap();
    assert_eq!(r.note.unwrap().name, "Renamed");
    assert_eq!(list(&p).unwrap()[0].note.as_ref().unwrap().name, "Renamed");
    let stray = d.0.join("stray.ddc");
    fs::copy(&p, &stray).unwrap();
    assert!(set_note(&p, &stray, &note("x")).is_err(), "only kept versions take a note");
}

#[test]
fn a_note_that_cannot_be_written_leaves_the_old_one() {
    let d = Dir::new();
    let (_m, p, _, _) = project(&d);
    let v = snapshot(&p, NOW, &note("Issued"), &Keep::default()).unwrap();
    // a folder with the name of the side file refuses the write on every system
    let side = note_path(&v.path).with_extension("json.tmp");
    fs::create_dir(&side).unwrap();
    assert!(set_note(&p, &v.path, &note("Renamed")).is_err());
    assert_eq!(list(&p).unwrap()[0].note.as_ref().unwrap().name, "Issued");
    fs::remove_dir(&side).unwrap();
    set_note(&p, &v.path, &note("Renamed")).unwrap();
    assert_eq!(list(&p).unwrap()[0].note.as_ref().unwrap().name, "Renamed");
    assert!(!side.exists());
}

#[test]
fn a_branch_starts_a_new_project_from_a_version() {
    let d = Dir::new();
    let (mut m, p, level, t) = project(&d);
    let empty = snapshot(&p, NOW, &note("Empty"), &Keep::default()).unwrap();
    wall(&mut m, 0.0, level, t);
    save(&m, &p);
    let now = file_hash(&p).unwrap();
    let target = d.0.join("option-b.ddc");
    branch(&p, &empty.path, &target).unwrap();
    assert_eq!(file_hash(&target).unwrap(), empty.hash.unwrap(), "the branch holds the version");
    assert_eq!(file_hash(&p).unwrap(), now, "the project is untouched");
    let e = branch(&p, &empty.path, &target).unwrap_err().to_string();
    assert!(e.contains("exists already"), "never overwritten: {e}");
    assert!(branch(&p, &p, &d.0.join("x.ddc")).is_err(), "only kept versions branch");
}

#[test]
fn quantities_and_cost_change_between_two_versions() {
    let d = Dir::new();
    let (mut m, p, level, t) = project(&d);
    let empty = record(&p, NOW, &Keep::default()).unwrap().added.unwrap();
    m.set_material_rate("brick", Some(&crate::MaterialRate { value: 100.0, unit: "m3".into() }))
        .unwrap();
    wall(&mut m, 0.0, level, t);
    save(&m, &p);
    let one = record(&p, NOW + 1000, &Keep::default()).unwrap().added.unwrap();
    let q = qty::compare_quantities(&empty.path, &one.path, &d.0.join("q")).unwrap();
    let b = q.iter().find(|x| x.material == "brick").unwrap_or_else(|| panic!("{q:?}"));
    // 6 m x 3 m x 0.2 m of brick, priced at 100 a cubic metre
    assert!((b.volume[1] - 3.6).abs() < 0.05, "{b:?}");
    assert_eq!(b.volume[0], 0.0);
    let c = b.cost_change().expect("both sides priced: the older one has no brick");
    assert!((c - b.volume[1] * 100.0).abs() < 1e-6, "{b:?}");
    // the same version against itself changes nothing
    assert!(qty::compare_quantities(&one.path, &one.path, &d.0.join("q2")).unwrap().is_empty());
    // the other way round the brick goes
    let back = qty::compare_quantities(&one.path, &empty.path, &d.0.join("q3")).unwrap();
    assert!(back.iter().any(|x| x.material == "brick" && x.volume_change() < -3.0), "{back:?}");
}

#[test]
fn a_name_with_an_impossible_time_is_no_version() {
    assert_eq!(parse(&format!("{NOW}.ddc")), Some((NOW, None)));
    assert_eq!(parse(&format!("{}.ddc", i64::MAX)), None);
    assert_eq!(parse(&format!("{}-00000000000000ff.ddc", i64::MAX)), None);
}
