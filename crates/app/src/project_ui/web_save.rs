// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Save, Save as and Open of a project in the browser: the project lives in the page's memory, so a
//! save writes its bytes to the file the person chose (or downloads them) and an open reads bytes.

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::web_io::Place;

/// File name a save suggests: the opened file's own name, else the project's.
fn suggested(a: &EditorApp) -> String {
    let ext = ddc_model::PROJECT_EXT;
    match a.ed.project_name().filter(|n| !n.trim().is_empty()) {
        Some(n) if n.to_lowercase().ends_with(&format!(".{ext}")) => n,
        Some(n) => format!("{}.{ext}", crate::data_ui::safe_stem(&n)),
        None => crate::web_files::file_name(a, ext),
    }
}

/// Save (`ask`: Save as). True when it began; a closed dialog drops the action that waited for it.
pub(super) fn save(a: &mut EditorApp, ask: bool) -> bool {
    if a.project_ui.web_saving || a.project_ui.job.is_some() || a.big.busy() || crate::web_files::saving() {
        status(a, "job.busy");
        return false;
    }
    if let Err(e) = crate::drawing::store::begin_save(a) {
        save_failed(a, &e, Again::Save(None));
        return false;
    }
    a.project_ui.web_saving = true;
    let (id, name) = (a.ed.project_id(), suggested(a));
    crate::web_io::place(a, id, name, ask, move |a, place| write(a, id, place));
    true
}

fn write(a: &mut EditorApp, id: u64, place: Place) {
    if place == Place::Cancelled || a.ed.project_id() != id {
        a.project_ui.web_saving = false;
        a.project_ui.sketches_after_save = false;
        forget_pending(a);
        return;
    }
    // the mark belongs to these bytes: an edit made while the browser writes stays unsaved
    let mut mark = a.ed.save_mark();
    mark.side = a.autosave.side_mark();
    match a.ed.model.to_bytes() {
        Ok(bytes) => {
            let to = place.clone();
            crate::web_io::put(a, place, bytes, move |a, r| finish(a, mark, &to, r));
        }
        Err(e) => finish(a, mark, &place, Err(e.to_string())),
    }
}

fn finish(a: &mut EditorApp, mark: SaveMark, place: &Place, r: Result<(), String>) {
    a.project_ui.web_saving = false;
    let sketches = std::mem::take(&mut a.project_ui.sketches_after_save);
    if let Err(e) = r {
        save_failed(a, &e, Again::Save(None));
        return;
    }
    let (key, name) = match place {
        Place::File(n) => ("project.saved", n.as_str()),
        Place::Download(n) => ("web_files.saved", n.as_str()),
        Place::Cancelled => return,
    };
    // a page that stores the project itself (the ERP) is not told that a copy was taken
    let hosted = a.chrome.hosted;
    if !hosted && a.ed.draft_saved(mark) {
        a.ed.set_host_name(name);
        crate::help::tutorial::note_wrote(crate::help::tutorial::Wrote::Project);
        if sketches {
            drafts::saved();
        }
        a.autosave.mark_saved(mark.rev, mark.side);
        crate::drawing::store::saved(a);
    }
    let msg = a.sh.cat.tf(key, &[("name", name)]);
    a.ed.status = Some(msg.clone());
    a.sh.toasts.push(Level::Success, msg, None);
    if let Some(p) = a.project_ui.after_save.take() {
        if hosted {
            proceed(a, p);
        } else {
            // edits made during the save still ask
            guard(a, p);
        }
    }
}

/// The project file chosen or dropped in the page, after the unsaved-work question.
pub(super) fn open(a: &mut EditorApp, path: PathBuf) {
    let name = file_name(&path);
    let (shown, opened) = (name.clone(), name.clone());
    let read = Rc::new(RefCell::new(None));
    let (got, p) = (read.clone(), path.clone());
    let steps: Vec<crate::web_files::Step> = vec![
        Box::new(move |_, _| {
            let b = ddc_model::fs::read(&p).map_err(|e| e.to_string())?;
            let mut m = ddc_model::Model::from_bytes(&b).map_err(|e| e.to_string())?;
            // a model that cannot be computed anew still opens with its figures
            let done = m.refresh_derived(None, &mut |_, _| Ok(())).ok().flatten();
            *read.borrow_mut() = Some((m, done));
            Ok(true)
        }),
        Box::new(move |a, _| {
            let (m, done) = got.borrow_mut().take().ok_or("no model")?;
            let level = crate::bigfile::open_level(&m);
            a.ed.adopt_untitled(m, level).map_err(|e| e.to_string())?;
            after_swap(a);
            a.ed.set_host_name(&opened);
            a.welcome_closed = true;
            if a.chrome.start.open {
                a.close_start();
            }
            a.default_view();
            super::requant::opened(a, done);
            Ok(true)
        }),
    ];
    let done: crate::web_files::Done = Box::new(move |a, r| {
        let project = has_sqlite_header(&path);
        #[cfg(target_arch = "wasm32")]
        ddc_model::webfs::release(&path);
        match r {
            Ok(()) => a.ed.status = Some(a.sh.cat.tf("web_files.opened", &[("name", &name)])),
            Err(_) if !project => {
                let c = &a.sh.cat;
                let (title, body) = (c.t("project.not_project.title"), c.t("project.not_project.body"));
                a.project_ui.notice = Some(Notice::Plain { title, body });
            }
            Err(e) => plain(a, "project.open_failed.title", "project.open_failed.body", &e),
        }
    });
    crate::web_files::run_steps(a, "job.title.open", STAGES_OPEN, shown, steps, done);
}

/// The file starts with the SQLite header; only its first 100 bytes are read, not the whole file.
fn has_sqlite_header(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = Vec::with_capacity(100);
    ddc_model::fs::File::open(path).and_then(|f| f.take(100).read_to_end(&mut head)).is_ok()
        && head.len() == 100
        && head.starts_with(b"SQLite format 3\0")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_files::{downloaded, play, pump, saving};
    use ddc_geom::v2;

    /// An app with one wall, as the page runs it.
    fn page(f: impl FnOnce(&mut EditorApp)) -> Vec<(String, Vec<u8>)> {
        play(true);
        downloaded();
        let mut ed = crate::editor::Editor::start_project().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
        let mut a = EditorApp::new(ed, None, "test".into());
        f(&mut a);
        play(false);
        downloaded()
    }

    fn walls(m: &ddc_model::Model) -> i64 {
        m.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
    }

    fn settle(a: &mut EditorApp) {
        for _ in 0..20 {
            if saving() {
                pump(a);
            }
        }
        assert!(!saving(), "the open never ended");
    }

    #[test]
    fn save_gives_the_project_as_a_file_and_clears_unsaved() {
        let mut hash = 0;
        let got = page(|a| {
            assert!(a.ed.is_dirty());
            hash = a.ed.model.content_hash().unwrap();
            assert!(a.run("file.save"));
            assert!(!a.ed.is_dirty(), "the file holds every edit");
            a.ed.commit_walls(vec![(v2(0.0, 3.0), v2(5.0, 3.0))]);
            assert!(a.ed.is_dirty(), "a later edit is unsaved again");
            assert!(a.run("file.save_as"));
        });
        assert_eq!(got.len(), 2);
        assert!(got[0].0.ends_with(".ddc"), "{}", got[0].0);
        assert_eq!(got[0].0, got[1].0, "the second save keeps the name");
        assert_eq!(ddc_model::Model::from_bytes(&got[0].1).unwrap().content_hash().unwrap(), hash);
        assert_ne!(ddc_model::Model::from_bytes(&got[1].1).unwrap().content_hash().unwrap(), hash);
    }

    /// "Save changes?" answered with Save: the file is written first, then the action runs.
    #[test]
    fn the_question_saves_and_goes_on() {
        let got = page(|a| {
            request_new(a);
            assert_eq!(a.project_ui.prompt, Some(Pending::New), "the question is up");
            a.project_ui.prompt = None;
            answer(a, Pending::New, Act::Save);
            assert!(!a.ed.is_dirty());
            assert_eq!(walls(&a.ed.model), 0, "the new project is open");
        });
        assert_eq!(got.len(), 1);
        assert_eq!(walls(&ddc_model::Model::from_bytes(&got[0].1).unwrap()), 1);
    }

    #[test]
    fn a_saved_file_opens_as_the_same_project() {
        let dir = ddc_model::temp_dir().join(format!("ddc_web_open_{}", ddc_model::process_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("House.ddc");
        page(|a| {
            std::fs::write(&file, a.ed.model.to_bytes().unwrap()).unwrap();
            let hash = a.ed.model.content_hash().unwrap();
            do_new(a);
            request_open(a, file.clone());
            settle(a);
            assert_eq!(a.ed.model.content_hash().unwrap(), hash);
            assert_eq!(a.ed.project_name().as_deref(), Some("House.ddc"));
            assert!(!a.ed.is_dirty());
            // not a project: a message, the open one stays
            std::fs::write(&file, b"no project").unwrap();
            request_open(a, file.clone());
            settle(a);
            assert!(a.project_ui.notice.is_some());
            assert_eq!(a.ed.model.content_hash().unwrap(), hash);
        });
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn the_sqlite_header_is_read_from_the_first_100_bytes() {
        let dir = std::env::temp_dir().join(format!("ddc_hdr_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = b"SQLite format 3\0".to_vec();
        b.resize(100, 0);
        let put = |n: &str, d: &[u8]| {
            let p = dir.join(n);
            std::fs::write(&p, d).unwrap();
            p
        };
        assert!(has_sqlite_header(&put("ok", &b)));
        assert!(has_sqlite_header(&put("long", &[b.clone(), vec![7; 10_000]].concat())));
        assert!(!has_sqlite_header(&put("short", &b[..99])));
        assert!(!has_sqlite_header(&put("other", &[b'x'; 200])));
        assert!(!has_sqlite_header(&dir.join("missing")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
