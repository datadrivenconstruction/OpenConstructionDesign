// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edits of a window that ended without a save, older than their project file: it was saved after
//! them. They never go back into that file. They wait in a folder of their own, are offered in one
//! list as separate copies, and only the person ends the offer.
use super::recover_win::{autosave_name, file_time_of, held_by, newest_first, of_dead_window, side_families, Recover};
use ddc_model::SnapInfo;
use std::path::{Path, PathBuf};
use web_time::{SystemTime, UNIX_EPOCH};

/// Folder of these snapshots inside the autosave folder: outside rotation.
pub const OLD_DIR: &str = "recovery-old";

/// Whose edits a snapshot of the list holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub snap: PathBuf,
    pub project: Option<PathBuf>,
    /// The time of the project file now.
    pub file_time: Option<SystemTime>,
}

/// Names the project of the snapshot beside it.
fn note_of(snap: &Path) -> PathBuf {
    let mut n = snap.as_os_str().to_owned();
    n.push(".project");
    n.into()
}

pub fn holds(snap: &Path) -> bool {
    snap.parent().and_then(Path::file_name).is_some_and(|n| n == OLD_DIR)
}

/// Moves a snapshot to the archive, with the note of its project.
pub fn archive(snap: &Path) -> Result<(), ddc_model::Error> {
    ddc_model::archive_snapshot(snap)?;
    if holds(snap) {
        let _ = std::fs::remove_file(note_of(snap));
    }
    Ok(())
}

/// The edits of dead windows and the ones put off that are older than the file `project` leave the
/// ordinary offer, which would bind them to it. `false`: some could not be moved.
pub(super) fn take(folder: &Path, project: &Path) -> bool {
    let Some(saved) = file_time_of(project) else { return true };
    let saved = saved.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let base = autosave_name(Some(project));
    let list = ddc_model::snapshot_list;
    let mut snaps: Vec<SnapInfo> = side_families(folder, &base).iter().flat_map(|f| list(f)).collect();
    snaps.retain(|s| of_dead_window(s, &base));
    snaps.extend(held_by(folder, Some(project), None, &list));
    let failed = snaps.iter().filter(|s| s.ms <= saved).filter(|s| !put_by(folder, project, &s.path)).count();
    failed == 0
}

/// The swept work at `snap` is older than `project`: names its owner, for [`gather`] to take it.
pub(crate) fn note_older(folder: &Path, snap: &Path, project: &Path) -> bool {
    let Some(name) = snap.file_name() else { return false };
    let dir = folder.join(OLD_DIR);
    let whose = project.display().to_string();
    std::fs::create_dir_all(&dir).is_ok()
        && ddc_io::fsutil::replace_durably_bytes(&note_of(&dir.join(name)), whose.as_bytes()).is_ok()
}

/// Takes the snapshots in `folder` that have a note already. One that cannot be moved stays in the
/// ordinary offer of work without a file.
pub(super) fn gather(folder: &Path) {
    for e in std::fs::read_dir(folder.join(OLD_DIR)).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(snap) = name.strip_suffix(".project").map(|n| folder.join(n)) else { continue };
        let whose = std::fs::read_to_string(e.path()).unwrap_or_default();
        if snap.is_file() && !whose.is_empty() {
            put_by(folder, Path::new(&whose), &snap);
        }
    }
}

fn put_by(folder: &Path, project: &Path, snap: &Path) -> bool {
    let Some(to) = snap.file_name().map(|n| folder.join(OLD_DIR).join(n)) else { return false };
    if contained(snap, project) {
        let _ = std::fs::remove_file(note_of(&to));
        return archive(snap).is_ok();
    }
    // the note first: a snapshot without it is nobody's
    !to.exists() && note_older(folder, snap, project) && std::fs::rename(snap, &to).is_ok()
}

/// The file stands exactly where the snapshot does and holds its drawings: nothing would be lost
/// with it. A file with more steps may hold ones the window had undone, so it does not count, and
/// neither does whatever cannot be read.
fn contained(snap: &Path, file: &Path) -> bool {
    const SAME: &str = "SELECT EXISTS(SELECT 1 FROM main.op) \
        AND NOT EXISTS(SELECT 1 FROM main.op WHERE coalesce(stamp, 0)=0) \
        AND NOT EXISTS(SELECT seq, stamp, length(inv) FROM main.op EXCEPT SELECT seq, stamp, length(inv) FROM saved.op) \
        AND NOT EXISTS(SELECT seq, stamp, length(inv) FROM saved.op EXCEPT SELECT seq, stamp, length(inv) FROM main.op)";
    const DRAWN: &str = "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table' AND name='underlay')";
    const MISSING: &str = "SELECT EXISTS(SELECT * FROM main.underlay EXCEPT SELECT * FROM saved.underlay)";
    let ask = || -> rusqlite::Result<bool> {
        let db = rusqlite::Connection::open_with_flags(snap, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.execute("ATTACH ?1 AS saved", [file.to_string_lossy()])?;
        let yes = |sql: &str| db.query_row(sql, [], |r| r.get::<_, bool>(0));
        Ok(yes(SAME)? && !(yes(DRAWN)? && yes(MISSING)?))
    };
    ask().unwrap_or(false)
}

/// All of them in one list, newest first, not checked yet. What a file holds by now is archived.
pub(super) fn list(folder: &Path) -> Option<Recover> {
    listed(folder, &|snap, file| contained(snap, file) && archive(snap).is_ok())
}

/// [`list`] without the snapshots `gone` answers for, given with their project.
fn listed(folder: &Path, gone: &dyn Fn(&Path, &Path) -> bool) -> Option<Recover> {
    let dir = folder.join(OLD_DIR);
    let mut r = Recover { file: dir.clone(), folder: folder.to_path_buf(), ..Default::default() };
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // the notes beside them end differently
        let Some(ms) = name.rsplit_once(".snap-").and_then(|(_, t)| t.parse::<u128>().ok()) else { continue };
        let path = e.path();
        let note = std::fs::read_to_string(note_of(&path)).unwrap_or_default();
        let project = (!note.is_empty()).then(|| PathBuf::from(note));
        if project.as_deref().is_some_and(|p| gone(&path, p)) {
            continue;
        }
        let file_time = project.as_deref().and_then(file_time_of);
        r.old.push(Owner { snap: path.clone(), project, file_time });
        r.unread.paths.push(path.clone());
        r.snaps.push(SnapInfo { path, ms, bytes: e.metadata().map_or(0, |m| m.len()), damage: None });
    }
    newest_first(&mut r.snaps);
    (!r.snaps.is_empty()).then_some(r)
}

/// Those of `project`, a file that is damaged: a copy of what it holds is wanted now.
pub(super) fn of(folder: &Path, project: &Path) -> Vec<SnapInfo> {
    listed(folder, &|_, _| false).and_then(|r| r.only(project)).map_or_else(Vec::new, |r| r.snaps)
}

impl Recover {
    /// The list of edits older than their files.
    pub fn is_old(&self) -> bool {
        !self.old.is_empty()
    }

    pub fn owner(&self, snap: &Path) -> Option<&Owner> {
        self.old.iter().find(|o| o.snap == snap)
    }

    /// Project and time of its file for the picked row.
    pub(super) fn whose(&self) -> (Option<PathBuf>, Option<SystemTime>) {
        match self.snaps.get(self.pick).and_then(|s| self.owner(&s.path)) {
            Some(o) => (o.project.clone(), o.file_time),
            None => (self.project.clone(), self.file_time),
        }
    }

    /// The list narrowed to the edits of `project`.
    pub(super) fn only(mut self, project: &Path) -> Option<Self> {
        let key = |p: &Path| crate::project::path_key(&std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()));
        let want = key(project);
        self.old.retain(|o| o.project.as_deref().is_some_and(|p| key(p) == want));
        let old = &self.old;
        self.snaps.retain(|s| old.iter().any(|o| o.snap == s.path));
        self.pick = 0;
        (!self.snaps.is_empty()).then_some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::super::recover_win::{layout_recover, pending_recoveries, undecided};
    use super::super::EditorApp;
    use super::*;
    use std::time::Duration;

    fn scratch(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("ddc-old-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (work, auto) = (d.join("work"), d.join("auto"));
        std::fs::create_dir_all(&work).unwrap();
        (d, work, auto)
    }

    /// A window of `project` died with an edit; the next start swept its work.
    fn died(work: &Path, auto: &Path, id: &str, project: &Path) {
        let w = work.join(format!("{id}.ddc"));
        let mut m = ddc_model::Model::open_working(w.to_str().unwrap()).unwrap();
        m.add_level("edit", 3.0).unwrap();
        drop(m);
        crate::project::write_note(&w, Some(project));
        assert!(crate::project::sweep_dir(work, auto).kept.is_empty());
        assert!(!w.exists());
    }

    /// Somebody saves the file after that.
    fn saved(project: &Path, bytes: &[u8]) {
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(project, bytes).unwrap();
    }

    #[test]
    fn several_projects_come_in_one_list_after_the_ordinary_offers() {
        let (d, work, auto) = scratch("many");
        let (pa, pb, pc) = (d.join("a.ddc"), d.join("b.ddc"), d.join("c.ddc"));
        died(&work, &auto, "1-0-1", &pa);
        died(&work, &auto, "2-0-1", &pb);
        died(&work, &auto, "3-0-1", &pc);
        saved(&pa, b"later a");
        saved(&pb, b"later b");
        for start in 1..=2 {
            let mut queue = pending_recoveries(&auto);
            assert_eq!(queue.len(), 2, "start {start}: one list, not a window for each");
            let first = queue.pop().unwrap();
            assert!(!first.is_old() && first.project.as_deref() == Some(pc.as_path()));
            let r = queue.pop().unwrap();
            assert!(r.is_old() && r.project.is_none(), "bound to no file");
            let mut who: Vec<_> = r.old.iter().map(|o| o.project.clone().unwrap()).collect();
            who.sort();
            assert_eq!(who, [pa.clone(), pb.clone()]);
            assert!(r.old.iter().all(|o| o.file_time.is_some()));
            assert_eq!(r.only(&pb).unwrap().snaps.len(), 1);
        }
        assert_eq!(undecided(&auto), [Some(pc)], "no promise binds the old ones to their files");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn edits_the_file_already_holds_are_not_offered() {
        let (d, work, auto) = scratch("contained");
        let p = d.join("p.ddc");
        died(&work, &auto, "1-0-1", &p);
        let snap = side_families(&auto, &autosave_name(Some(&p))).iter().flat_map(|f| ddc_model::snapshots_of(f)).next();
        let snap = std::fs::read(snap.unwrap()).unwrap();
        // the same work, saved
        saved(&p, &snap);
        assert!(pending_recoveries(&auto).is_empty());
        assert_eq!(auto.join("_archive").read_dir().unwrap().count(), 1, "moved, not deleted");
        // a file of other work does not hold them
        died(&work, &auto, "2-0-1", &p);
        std::thread::sleep(Duration::from_millis(1100));
        let mut m = ddc_model::Model::open_working(work.join("other.ddc").to_str().unwrap()).unwrap();
        m.add_level("other", 6.0).unwrap();
        let copy = m.autosave_as(&d.join("other.ddc"), 1).unwrap();
        std::fs::write(&p, std::fs::read(copy).unwrap()).unwrap();
        drop(m);
        let found = pending_recoveries(&auto);
        assert!(found.len() == 1 && found[0].is_old());
        let _ = std::fs::remove_dir_all(d);
    }

    /// The program ends again after the file was saved: the second promise does not take the older
    /// edits along into an offer bound to the file.
    #[test]
    fn a_second_crash_does_not_bind_the_older_edits_to_the_newer_file() {
        let (d, work, auto) = scratch("again");
        let p = d.join("p.ddc");
        std::fs::write(&p, b"first").unwrap();
        died(&work, &auto, "1-0-1", &p);
        saved(&p, b"saved later");
        std::thread::sleep(Duration::from_millis(1100));
        died(&work, &auto, "2-0-1", &p);
        let mut queue = pending_recoveries(&auto);
        assert_eq!(queue.len(), 2);
        let bound = queue.pop().unwrap();
        assert!(!bound.is_old() && bound.snaps.len() == 1, "only the newer edits");
        assert!(queue[0].is_old() && queue[0].snaps.len() == 1);
        assert_eq!(std::fs::read(&p).unwrap(), b"saved later");
        let _ = std::fs::remove_dir_all(d);
    }

    /// The window died, somebody saved the file, and only then the program starts again.
    #[test]
    fn a_file_saved_before_the_next_start_gives_the_same_offer() {
        let (d, work, auto) = scratch("before");
        let p = d.join("p.ddc");
        std::fs::write(&p, b"first").unwrap();
        let w = work.join("1-0-1.ddc");
        let mut m = ddc_model::Model::open_working(w.to_str().unwrap()).unwrap();
        m.add_level("edit", 3.0).unwrap();
        drop(m);
        crate::project::write_note(&w, Some(&p));
        saved(&p, b"saved later");
        assert!(crate::project::sweep_dir(&work, &auto).kept.is_empty());
        for start in 1..=2 {
            let found = pending_recoveries(&auto);
            assert_eq!(found.len(), 1, "start {start}: once, not also as work of no file");
            assert!(found[0].is_old());
            assert_eq!(found[0].whose(), (Some(p.clone()), file_time_of(&p)), "its name and both dates");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// The window had only undone steps the file still holds: that is work too.
    #[test]
    fn undone_steps_are_not_taken_for_edits_the_file_holds() {
        let (d, work, auto) = scratch("undone");
        let p = d.join("p.ddc");
        let w = work.join("1-0-1.ddc");
        let mut m = ddc_model::Model::open_working(w.to_str().unwrap()).unwrap();
        m.add_level("one", 3.0).unwrap();
        m.add_level("two", 6.0).unwrap();
        let file = std::fs::read(m.autosave_as(&d.join("full.ddc"), 1).unwrap()).unwrap();
        m.undo().unwrap();
        drop(m);
        crate::project::write_note(&w, Some(&p));
        assert!(crate::project::sweep_dir(&work, &auto).kept.is_empty());
        saved(&p, &file);
        let found = pending_recoveries(&auto);
        assert!(found.len() == 1 && found[0].is_old());
        let _ = std::fs::remove_dir_all(d);
    }

    /// The file is damaged later: its dialog lists these edits too, whatever the file still says,
    /// and Later there leaves them in their own list.
    #[test]
    fn the_dialog_of_a_damaged_file_leaves_them_in_their_list() {
        use super::super::recover_win::{all_for, hold_snapshots, settle_recovery};
        let (d, work, auto) = scratch("damaged");
        let p = d.join("p.ddc");
        died(&work, &auto, "1-0-1", &p);
        saved(&p, b"saved later");
        let snap = pending_recoveries(&auto).pop().unwrap().snaps[0].path.clone();
        // readable steps, equal to the snapshot's: still a copy worth showing
        std::fs::write(&p, std::fs::read(&snap).unwrap()).unwrap();
        let r = all_for(&auto, &p).expect("listed");
        assert_eq!(r.snaps[0].path, snap);
        std::fs::write(&p, b"damaged").unwrap();
        for _ in 0..4 {
            assert_eq!(hold_snapshots(&auto, &r.snaps), 0);
            settle_recovery(&auto, Some(&p));
        }
        assert!(snap.exists());
        assert!(pending_recoveries(&auto).pop().is_some_and(|r| r.is_old()), "still offered");
        let _ = std::fs::remove_dir_all(d);
    }

    fn texts(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => {}
        }
    }

    /// The person clicks the button with the text `key`; returns what was shown before.
    fn click(a: &mut EditorApp, ctx: &egui::Context, key: &str) -> Vec<String> {
        let label = a.sh.cat.t(key);
        let mut go = |events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
            let out = ctx.run(egui::RawInput { screen_rect, events, ..Default::default() }, |c| layout_recover(a, c));
            let mut all = vec![];
            out.shapes.iter().for_each(|s| texts(&s.shape, &mut all));
            all
        };
        for _ in 0..3 {
            go(vec![]);
        }
        let shown = go(vec![]);
        let at = shown.iter().find(|t| t.0 == label).unwrap_or_else(|| panic!("no {label}: {shown:?}")).1.center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        go(vec![egui::Event::PointerMoved(at)]);
        go(vec![press(true)]);
        go(vec![press(false)]);
        shown.into_iter().map(|t| t.0).collect()
    }

    #[test]
    fn only_an_explicit_discard_ends_the_offer_after_one_question() {
        let (d, work, auto) = scratch("clicks");
        let p = d.join("house.ddc");
        died(&work, &auto, "1-0-1", &p);
        saved(&p, b"saved later");
        let mut a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
        a.prefs.autosave_dir = auto.display().to_string();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        // more often than an ordinary offer may be put off
        for _ in 0..4 {
            a.recover = pending_recoveries(&auto).pop();
            let shown = click(&mut a, &ctx, "recover.later");
            assert!(a.recover.is_none());
            let has = |s: &str| shown.iter().any(|t| t.contains(s));
            assert!(has(&a.sh.cat.t("recover.old_lead")), "{shown:?}");
            assert!(has("house.ddc"), "{shown:?}");
        }
        a.recover = pending_recoveries(&auto).pop();
        click(&mut a, &ctx, "recover.discard_all");
        assert!(a.recover.as_ref().is_some_and(Recover::is_old), "asked first");
        assert!(list(&auto).is_some());
        click(&mut a, &ctx, "recover.confirm_yes");
        assert!(a.recover.is_none());
        assert!(pending_recoveries(&auto).is_empty(), "decided");
        assert_eq!(auto.join(OLD_DIR).read_dir().unwrap().count(), 1, "only the archive is left");
        assert_eq!(std::fs::read(&p).unwrap(), b"saved later");
        let _ = std::fs::remove_dir_all(d);
    }
}
