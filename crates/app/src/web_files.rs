// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Files in the browser: there is no system dialog and no disk, so an export is built in memory and
//! handed over as a download. What cannot be made that way is refused with a reason, never in silence.

use crate::shell::EditorApp;

/// Text key: the command needs the desktop program.
pub const DESKTOP: &str = "data_export.web.desktop";

/// Commands that write or read a file by its path and have no in-memory form.
const OFF: [&str; 5] = ["data.export_pdf", "data.export_dwg", "data.export_xlsx", "data.import_xlsx", "data.sync_xlsx"];

#[cfg(test)]
thread_local! {
    static PLAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static GOT: std::cell::RefCell<Vec<(String, Vec<u8>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This build runs in a page.
pub fn in_browser() -> bool {
    #[cfg(test)]
    if PLAY.with(|p| p.get()) {
        return true;
    }
    cfg!(target_arch = "wasm32")
}

/// The reason (text key) the browser edition cannot run command `id`.
pub fn off(id: &str) -> Option<&'static str> {
    (in_browser() && OFF.contains(&id)).then_some(DESKTOP)
}

/// Hover text of the menu row of `id`: the reason where the browser cannot run it. A greyed menu
/// row is still an enabled widget for the toolkit, so its disabled-hover text never shows.
pub fn tip(id: &str, usual: &str) -> String {
    off(id).map_or_else(|| usual.to_string(), |k| crate::tr(k, &[]))
}

/// Download name: the project's name with `ext`.
pub fn file_name(a: &EditorApp, ext: &str) -> String {
    let name = a.ed.model.project_info().map(|p| p.name).unwrap_or_default();
    format!("{}.{ext}", crate::data_ui::safe_stem(&name))
}

/// Stages of an IFC save in the browser, one frame each.
pub const SAVE_STAGES: &[&str] = &["save.stage.write", "save.stage.verify"];

/// One stage of a browser save, called once per frame until it says it is done (`Ok(true)`);
/// a long stage does a share per call and counts it on the progress.
pub type Step = Box<dyn FnMut(&mut EditorApp, &crate::jobs::Progress) -> Result<bool, String>>;

/// The time a stage may take in one frame before it hands the frame back.
pub const FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(120);
/// Gets the outcome once every stage ran or one failed; not called after a Cancel.
pub type Done = Box<dyn FnOnce(&mut EditorApp, Result<(), String>)>;

/// A save in the browser: no threads, so it moves one stage per frame and the frame between
/// them draws its card; Cancel takes effect between stages.
struct WebSave {
    name: String,
    stages: &'static [&'static str],
    /// The card was drawn once; the work starts on the next frame.
    shown: bool,
    steps: std::collections::VecDeque<Step>,
    done: Option<Done>,
    watch: crate::jobs::Watch,
}

thread_local! {
    static SAVE: std::cell::RefCell<Option<WebSave>> = const { std::cell::RefCell::new(None) };
}

/// Starts a staged browser save: `steps[i]` runs in its own frame under `stages[i]`.
pub fn run_steps(a: &mut EditorApp, title: &'static str, stages: &'static [&'static str], name: String, steps: Vec<Step>, done: Done) {
    if saving() {
        a.ed.status = Some(a.sh.cat.t("job.busy"));
        return;
    }
    let ctl = crate::jobs::Progress::new();
    ctl.phase(stages[0], 0.0, 1.0 / stages.len() as f32);
    let w = WebSave {
        name,
        stages,
        shown: false,
        steps: steps.into(),
        done: Some(done),
        watch: crate::jobs::Watch::new(title, ctl),
    };
    SAVE.with(|s| *s.borrow_mut() = Some(w));
}

/// The open model as IFC, downloaded; the card shows the stages, the outcome goes to the status line.
pub fn ifc(a: &mut EditorApp, schema: ddc_io::ifc::IfcSchema) {
    use std::{cell::RefCell, rc::Rc};
    let name = file_name(a, "ifc");
    let opts = Rc::new(crate::save::job::exchange(schema));
    let draft = Rc::new(RefCell::new(None));
    let (d1, d2, o1, o2, n2, n3) = (draft.clone(), draft, opts.clone(), opts, name.clone(), name.clone());
    let steps: Vec<Step> = vec![
        Box::new(move |a: &mut EditorApp, _: &crate::jobs::Progress| {
            *d1.borrow_mut() = Some(ddc_io::ifc::export_ifc_draft(&a.ed.model, &o1)?);
            Ok(true)
        }),
        Box::new(move |_a: &mut EditorApp, _: &crate::jobs::Progress| {
            let d = d2.borrow_mut().take().ok_or("no draft")?;
            let (text, warnings) = ddc_io::ifc::finish_ifc_draft(d, &o2)?;
            for x in &warnings {
                eprintln!("IFC: {x}");
            }
            download(&n2, text.as_bytes()).map(|()| true)
        }),
    ];
    let done: Done = Box::new(move |a: &mut EditorApp, done: Result<(), String>| {
        if done.is_ok() {
            crate::help::tutorial::note_wrote(crate::help::tutorial::Wrote::Ifc);
        }
        a.ed.status = Some(match done {
            Ok(()) => a.sh.cat.tf("data_export.web.saved", &[("file", &n3)]),
            Err(e) => a.sh.cat.tf("mx.failed", &[("fmt", "IFC"), ("error", &e)]),
        });
    });
    run_steps(a, "job.title.export", SAVE_STAGES, name, steps, done);
}

/// Per frame: one stage of a running browser save at most.
pub fn pump(a: &mut EditorApp) {
    let Some(mut w) = SAVE.with(|s| s.borrow_mut().take()) else {
        return;
    };
    if w.watch.ctl.is_cancelled() {
        a.ed.status = Some(a.sh.cat.t("job.cancelled"));
        return;
    }
    if !w.shown {
        w.shown = true;
        SAVE.with(|s| *s.borrow_mut() = Some(w));
        return;
    }
    let Some(step) = w.steps.front_mut() else {
        return;
    };
    let r = step(a, &w.watch.ctl);
    if matches!(r, Ok(false)) {
        SAVE.with(|s| *s.borrow_mut() = Some(w));
        return;
    }
    w.steps.pop_front();
    let r = r.map(|_| ());
    if r.is_ok() && !w.steps.is_empty() {
        let n = w.stages.len() as f32;
        let k = (w.stages.len() - w.steps.len()).min(w.stages.len() - 1);
        w.watch.ctl.phase(w.stages[k], k as f32 / n, (k + 1) as f32 / n);
        SAVE.with(|s| *s.borrow_mut() = Some(w));
        return;
    }
    if let Some(done) = w.done.take() {
        done(a, r);
    }
}

/// The running browser save for the status bar and the task card.
pub fn save_view(_a: &EditorApp) -> Option<crate::jobs::JobView> {
    SAVE.with(|s| s.borrow().as_ref().map(|w| w.watch.view(w.stages, Some(w.name.clone()))))
}

/// Cancel on the card: the save stops before its next stage and nothing is downloaded.
pub fn save_cancel(_a: &mut EditorApp) {
    SAVE.with(|s| {
        if let Some(w) = s.borrow().as_ref() {
            w.watch.ctl.cancel();
        }
    });
}

/// A browser save runs (the frame asks for the next one).
pub fn saving() -> bool {
    SAVE.with(|s| s.borrow().is_some())
}

/// Gives `bytes` to the person as the file `name`.
#[cfg(not(target_arch = "wasm32"))]
pub fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
    #[cfg(test)]
    if in_browser() {
        GOT.with(|g| g.borrow_mut().push((name.to_string(), bytes.to_vec())));
        return Ok(());
    }
    let _ = bytes;
    Err(format!("{name}: no browser"))
}

#[cfg(target_arch = "wasm32")]
pub fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
    click(name, bytes).map_err(|e| format!("{name}: {e:?}"))
}

#[cfg(target_arch = "wasm32")]
fn click(name: &str, bytes: &[u8]) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::{closure::Closure, JsCast, JsValue};
    let no = || JsValue::from_str("no page");
    let win = web_sys::window().ok_or_else(no)?;
    let doc = win.document().ok_or_else(no)?;
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a")?.unchecked_into();
    a.set_href(&url);
    a.set_download(name);
    a.click();
    // the browser reads the data after the click: free it a minute later
    let free = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    win.set_timeout_with_callback_and_timeout_and_arguments_0(free.unchecked_ref(), 60_000)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_ui::EXPORT_ROWS;
    use ddc_geom::v2;

    /// The frames a browser save takes, to its end.
    fn settle(a: &mut EditorApp) {
        for _ in 0..10 {
            if !saving() {
                return;
            }
            pump(a);
        }
        panic!("the browser save never ended");
    }

    /// Runs `f` as the browser would; gives back what was downloaded.
    fn page(f: impl FnOnce(&mut EditorApp)) -> Vec<(String, Vec<u8>)> {
        PLAY.with(|p| p.set(true));
        GOT.with(|g| g.borrow_mut().clear());
        let mut ed = crate::editor::Editor::start_project().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
        let mut a = EditorApp::new(ed, None, "test".into());
        f(&mut a);
        settle(&mut a);
        PLAY.with(|p| p.set(false));
        GOT.with(|g| std::mem::take(&mut *g.borrow_mut()))
    }

    #[test]
    fn every_export_row_gives_a_file_or_a_reason() {
        for (id, ..) in EXPORT_ROWS {
            let mut said = String::new();
            let got = page(|a| {
                assert!(a.run(id), "{id}");
                if let Some(d) = a.data.mesh.take() {
                    crate::mesh_io::save_dialog(a, &d);
                }
                settle(a);
                said = a.ed.status.clone().unwrap_or_default();
                if let Some(key) = off(id) {
                    assert_eq!(said, a.sh.cat.t(key), "{id}");
                }
            });
            assert!(!said.is_empty(), "{id}: silent");
            let off = OFF.contains(&id);
            assert_eq!(got.len(), usize::from(!off), "{id}: {said}");
            for (name, bytes) in got {
                let start: &[u8] = match id {
                    "data.export_ifc4x3" | "data.export_ifc2x3" | "data.export_step" => b"ISO-10303-21;",
                    "data.export_gltf" => b"glTF",
                    "data.export_3mf" => b"PK",
                    _ => b"",
                };
                assert!(bytes.len() > 100 && bytes.starts_with(start), "{id}: {name}, {} bytes", bytes.len());
            }
        }
    }

    #[test]
    fn the_two_ifc_schemas_are_the_ones_asked_for() {
        for (id, schema) in [("data.export_ifc4x3", "IFC4X3"), ("data.export_ifc2x3", "IFC2X3")] {
            let got = page(|a| assert!(a.run(id)));
            let text = String::from_utf8_lossy(&got[0].1);
            assert!(text.contains(schema), "{id}");
            assert!(text.contains("IFCWALL"), "{id}: the wall is in the file");
        }
    }

    /// The delivery guide waits for an IFC file: a download is one.
    #[test]
    fn a_downloaded_ifc_counts_in_the_guide() {
        let before = crate::help::tutorial::file_counts()[1];
        page(|a| assert!(a.run("data.export_ifc4x3")));
        assert!(crate::help::tutorial::file_counts()[1] > before);
    }

    #[test]
    fn saving_to_ifc_downloads_too() {
        for id in ["file.save_ifc", "file.save_ifc_as", "data.export_ifc"] {
            assert_eq!(page(|a| assert!(a.run(id))).len(), 1, "{id}");
        }
    }

    /// A browser save never holds a frame for the whole export: the command only starts it, the
    /// next frame draws its card, then one stage per frame, each well under half a second; a
    /// Cancel between stages downloads nothing. IFC, glTF and the mesh formats alike.
    #[test]
    fn a_browser_save_moves_one_stage_per_frame_and_cancels_between() {
        use std::time::Duration;
        use web_time::Instant;
        for id in ["file.save_ifc", "data.export_gltf", "data.export_3mf", "data.export_stl", "data.export_obj"] {
            for cancel in [false, true] {
                PLAY.with(|p| p.set(true));
                GOT.with(|g| g.borrow_mut().clear());
                let mut ed = crate::editor::Editor::start_project().unwrap();
                let walls: Vec<_> = (0..40).map(|i| (v2(0.0, i as f64), v2(6.0, i as f64))).collect();
                ed.commit_walls(walls);
                let mut a = EditorApp::new(ed, None, "test".into());
                let before = a.ed.model.content_hash().unwrap();
                let mut longest = Duration::ZERO;
                let t = Instant::now();
                assert!(a.run(id), "{id}");
                if let Some(d) = a.data.mesh.take() {
                    crate::mesh_io::save_dialog(&mut a, &d);
                }
                longest = longest.max(t.elapsed());
                let v = crate::shell::tasks_ui::current(&a).unwrap_or_else(|| panic!("{id}: no card"));
                assert!(v.cancellable, "{id}");
                let mut stages = vec![v.stage];
                let mut frames = 0;
                while saving() {
                    assert!(GOT.with(|g| g.borrow().is_empty()), "{id}: downloaded before its last stage");
                    if cancel && frames == 2 {
                        crate::shell::tasks_ui::cancel(&mut a);
                    }
                    let t = Instant::now();
                    pump(&mut a);
                    longest = longest.max(t.elapsed());
                    frames += 1;
                    if let Some(v) = crate::shell::tasks_ui::current(&a) {
                        if stages.last() != Some(&v.stage) {
                            stages.push(v.stage);
                        }
                    }
                    assert!(frames < 10, "{id}: the save never ended");
                }
                PLAY.with(|p| p.set(false));
                let got = GOT.with(|g| std::mem::take(&mut *g.borrow_mut()));
                assert!(longest < Duration::from_millis(500), "{id}: a frame froze for {longest:?}");
                assert!(frames >= 3, "{id}: the card frame, then a frame per stage: {frames}");
                assert_eq!(a.ed.model.content_hash().unwrap(), before, "{id}: a save reads the model only");
                if cancel {
                    assert!(got.is_empty(), "{id}: a cancel downloads nothing");
                    assert_eq!(a.ed.status.as_deref(), Some(a.sh.cat.t("job.cancelled").as_str()), "{id}");
                } else {
                    assert_eq!(got.len(), 1, "{id}: {:?}", a.ed.status);
                    assert!(stages.len() >= 2, "{id}: {stages:?}");
                }
            }
        }
    }

    /// A big model (2000 walls on 25 levels) in the browser: the bodies are built a share per
    /// frame, every frame stays under half a second, the card counts elements upwards to the
    /// whole, and a Cancel in the middle of the build downloads nothing and changes nothing.
    #[test]
    fn a_big_browser_export_builds_its_bodies_a_share_per_frame() {
        use std::time::Duration;
        use web_time::Instant;
        let mut ed = crate::editor::Editor::start_project().unwrap();
        for k in 0..25 {
            let l = ed.model.add_level(&format!("L{k}"), k as f64 * 3.0).unwrap();
            ed.set_level(l);
            ed.commit_walls((0..80).map(|i| (v2(0.0, i as f64), v2(4.0, i as f64))).collect());
        }
        let walls: i64 = ed.model.sql().query_row("SELECT COUNT(*) FROM wall", [], |r| r.get(0)).unwrap();
        assert!(walls >= 2000, "{walls} walls");
        let level = ed.level;
        let bytes = ed.model.to_bytes().unwrap();
        for id in ["data.export_gltf", "data.export_stl"] {
            for cancel in [false, true] {
                PLAY.with(|p| p.set(true));
                GOT.with(|g| g.borrow_mut().clear());
                let mut ed = crate::editor::Editor::start_project().unwrap();
                ed.model = ddc_model::Model::from_bytes(&bytes).unwrap();
                ed.set_level(level);
                ed.reload().unwrap();
                let mut a = EditorApp::new(ed, None, "test".into());
                let before = a.ed.model.content_hash().unwrap();
                let mut longest = Duration::ZERO;
                let t = Instant::now();
                assert!(a.run(id), "{id}");
                if let Some(d) = a.data.mesh.take() {
                    crate::mesh_io::save_dialog(&mut a, &d);
                }
                longest = longest.max(t.elapsed());
                let (mut build_frames, mut last, mut whole) = (0, 0, 0);
                let mut frames = 0;
                while saving() {
                    let v = crate::shell::tasks_ui::current(&a).expect("the card shows the export");
                    if v.stage == "job.stage.meshes" {
                        assert!(v.counts.0 >= last, "{id}: the count went back {} < {last}", v.counts.0);
                        (last, whole) = (v.counts.0, v.counts.1);
                        if cancel && last > 0 && last < whole {
                            crate::shell::tasks_ui::cancel(&mut a);
                        }
                        build_frames += 1;
                    }
                    let t = Instant::now();
                    pump(&mut a);
                    longest = longest.max(t.elapsed());
                    frames += 1;
                    assert!(frames < 2000, "{id}: the export never ended");
                }
                PLAY.with(|p| p.set(false));
                let got = GOT.with(|g| std::mem::take(&mut *g.borrow_mut()));
                assert!(longest < Duration::from_millis(500), "{id}: a frame froze for {longest:?}");
                assert!(whole >= 2000, "{id}: the card counts elements: {whole}");
                assert!(build_frames > 2, "{id}: the bodies took {build_frames} frames");
                assert_eq!(a.ed.model.content_hash().unwrap(), before, "{id}");
                assert_eq!(a.ed.level, level, "{id}: the view is back on its level");
                if cancel {
                    assert!(got.is_empty(), "{id}: a cancel mid-build downloads nothing");
                    assert!(last < whole, "{id}: cancelled at {last} of {whole}");
                    assert_eq!(a.ed.status.as_deref(), Some(a.sh.cat.t("job.cancelled").as_str()), "{id}");
                } else {
                    assert_eq!(got.len(), 1, "{id}: {:?}", a.ed.status);
                }
            }
        }
    }

    /// One level with 5100 joined walls (a 50 x 50 grid of rooms) in the browser: its walls
    /// are built a share per frame, every frame stays under half a second, the count rises to
    /// the whole, the file has as many triangles as a build in one go, and a Cancel in the
    /// middle downloads nothing and changes nothing.
    #[test]
    fn one_big_level_is_built_a_share_of_walls_per_frame() {
        use std::time::Duration;
        use web_time::Instant;
        let mut ed = crate::editor::Editor::start_project().unwrap();
        let (level, t) = (ed.level, ed.types[1].id);
        let spec = |a: (f64, f64), b: (f64, f64)| ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        let mut specs = vec![];
        for i in 0..51 {
            for j in 0..50 {
                let (x, y) = (i as f64 * 3.0, j as f64 * 3.0);
                specs.push(spec((x, y), (x, y + 3.0)));
                specs.push(spec((y, x), (y + 3.0, x)));
            }
        }
        ed.model.add_walls(&specs).unwrap();
        ed.reload().unwrap();
        assert!(ed.walls.len() >= 5000, "{} walls", ed.walls.len());
        let bytes = ed.model.to_bytes().unwrap();
        let (one_go, _) = crate::mesh_io::mesh_set(&mut ed, "t", None).unwrap();
        let triangles = one_go.triangle_count();
        for (id, cancel) in [("data.export_stl", false), ("data.export_gltf", false), ("data.export_gltf", true)] {
            PLAY.with(|p| p.set(true));
            GOT.with(|g| g.borrow_mut().clear());
            let mut ed = crate::editor::Editor::start_project().unwrap();
            ed.model = ddc_model::Model::from_bytes(&bytes).unwrap();
            ed.level = level;
            ed.reload().unwrap();
            let mut a = EditorApp::new(ed, None, "test".into());
            let (before, walls) = (a.ed.model.content_hash().unwrap(), a.ed.walls.len());
            let mut longest = Duration::ZERO;
            let t = Instant::now();
            assert!(a.run(id), "{id}");
            if let Some(d) = a.data.mesh.take() {
                crate::mesh_io::save_dialog(&mut a, &d);
            }
            longest = longest.max(t.elapsed());
            let (mut build_frames, mut last, mut whole, mut frames) = (0, 0, 0, 0);
            while saving() {
                let v = crate::shell::tasks_ui::current(&a).expect("the card shows the export");
                if v.stage == "job.stage.meshes" {
                    assert!(v.counts.0 >= last, "{id}: the count went back {} < {last}", v.counts.0);
                    (last, whole) = (v.counts.0, v.counts.1);
                    if cancel && last > 0 && last < whole {
                        crate::shell::tasks_ui::cancel(&mut a);
                    }
                    build_frames += 1;
                }
                let t = Instant::now();
                pump(&mut a);
                longest = longest.max(t.elapsed());
                frames += 1;
                assert!(frames < 5000, "{id}: the export never ended");
            }
            PLAY.with(|p| p.set(false));
            let got = GOT.with(|g| std::mem::take(&mut *g.borrow_mut()));
            assert!(longest < Duration::from_millis(500), "{id}: a frame froze for {longest:?}");
            assert!(whole >= 5000, "{id}: the card counts elements: {whole}");
            assert!(build_frames >= 3, "{id}: the walls took {build_frames} frames");
            assert_eq!(a.ed.model.content_hash().unwrap(), before, "{id}");
            assert_eq!((a.ed.level, a.ed.walls.len()), (level, walls), "{id}: the view is as it was");
            if cancel {
                assert!(got.is_empty(), "{id}: a cancel mid-build downloads nothing");
                assert!(last < whole, "{id}: cancelled at {last} of {whole}");
                continue;
            }
            assert_eq!(got.len(), 1, "{id}: {:?}", a.ed.status);
            if id == "data.export_stl" {
                let n = u32::from_le_bytes(got[0].1[80..84].try_into().unwrap()) as usize;
                assert_eq!(n, triangles, "the shares give the bodies of a build in one go");
            }
        }
    }

    /// A big level off view is built on a copy loaded once: the frames of its shares and of
    /// its end reload nothing, and the bodies are those of a build in one go.
    #[test]
    fn a_big_level_off_view_is_loaded_once_not_every_frame() {
        let mut ed = crate::editor::Editor::start_project().unwrap();
        let (on_view, t) = (ed.level, ed.types[1].id);
        let level = ed.model.add_level("Big", 3.0).unwrap();
        let spec = |a: (f64, f64), b: (f64, f64)| ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        let mut specs = vec![];
        for i in 0..31 {
            for j in 0..30 {
                let (x, y) = (i as f64 * 3.0, j as f64 * 3.0);
                specs.push(spec((x, y), (x, y + 3.0)));
                specs.push(spec((y, x), (y + 3.0, x)));
            }
        }
        ed.model.add_walls(&specs).unwrap();
        ed.reload().unwrap();
        assert!(ed.walls.len() < 10, "the level on view is the small one");
        let bytes = ed.model.to_bytes().unwrap();
        let (one_go, _) = crate::mesh_io::mesh_set(&mut ed, "t", None).unwrap();
        let triangles = one_go.triangle_count();
        PLAY.with(|p| p.set(true));
        GOT.with(|g| g.borrow_mut().clear());
        let mut ed = crate::editor::Editor::start_project().unwrap();
        ed.model = ddc_model::Model::from_bytes(&bytes).unwrap();
        ed.level = on_view;
        ed.reload().unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        assert!(a.run("data.export_stl"));
        if let Some(d) = a.data.mesh.take() {
            crate::mesh_io::save_dialog(&mut a, &d);
        }
        let reloads = || crate::editor::RELOADS.with(|n| n.get());
        let (mut frames, mut loading, mut build_frames) = (0, 0, 0);
        while saving() {
            let building = crate::shell::tasks_ui::current(&a).is_some_and(|v| v.stage == "job.stage.meshes");
            let n = reloads();
            pump(&mut a);
            if building {
                build_frames += 1;
                loading += usize::from(reloads() > n);
            }
            frames += 1;
            assert!(frames < 5000, "the export never ended");
        }
        PLAY.with(|p| p.set(false));
        let got = GOT.with(|g| std::mem::take(&mut *g.borrow_mut()));
        assert!(build_frames >= 3, "the walls took {build_frames} frames");
        assert!(loading <= 2, "{loading} of {build_frames} build frames loaded a level");
        assert_eq!((a.ed.level, a.ed.walls.len() < 10), (on_view, true), "the view is as it was");
        assert_eq!(got.len(), 1, "{:?}", a.ed.status);
        let n = u32::from_le_bytes(got[0].1[80..84].try_into().unwrap()) as usize;
        assert_eq!(n, triangles, "the copy gives the bodies of a build in one go");
    }

    /// A command that would open a system dialog says why nothing opened.
    #[test]
    fn a_dialog_the_browser_does_not_have_is_reported() {
        let mut said = None;
        page(|a| {
            let ctx = egui::Context::default();
            assert!(crate::file_pick::Dlg::new().pick_file().is_none());
            a.ed.status = None;
            crate::file_pick::frame(a, &ctx);
            said = a.ed.status.clone();
            a.ed.status = None;
            crate::file_pick::Dlg::new().save_file_then(a, |_, p| assert!(p.is_none()));
            crate::file_pick::frame(a, &ctx);
            assert_eq!(a.ed.status, said);
            assert_eq!(said, Some(a.sh.cat.t(DESKTOP)));
        });
        assert!(said.is_some());
    }

    #[test]
    fn a_stored_draft_clears_unsaved_until_the_next_edit() {
        let mut ed = crate::editor::Editor::start_project().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
        assert!(ed.is_dirty());
        let mark = ed.save_mark();
        assert!(ed.draft_saved(mark));
        assert!(!ed.is_dirty());
        assert!(ed.project.path().is_none(), "a draft is no file");
        // edited while the host was storing: still unsaved
        ed.commit_walls(vec![(v2(0.0, 3.0), v2(5.0, 3.0))]);
        let mark = ed.save_mark();
        ed.commit_walls(vec![(v2(0.0, 6.0), v2(5.0, 6.0))]);
        assert!(ed.draft_saved(mark));
        assert!(ed.is_dirty());
        // a draft of another model says nothing about this one
        ed.new_project().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
        assert!(ed.is_dirty() && !ed.draft_saved(mark) && ed.is_dirty());
    }

    /// The page tells the editor; an older editor without the call still saves.
    #[test]
    fn the_page_reports_a_stored_draft() {
        assert!(include_str!("../../../tools/web/entry.js").contains("ed.mark_saved?.();"));
        assert!(include_str!("web.rs").contains("pub fn mark_saved("));
    }

    #[test]
    fn a_greyed_row_says_why_on_hover() {
        page(|_| {
            for id in OFF {
                assert_eq!(tip(id, "usual"), crate::tr(DESKTOP, &[]), "{id}");
            }
            assert_eq!(tip("data.export_stl", "usual"), "usual");
        });
        assert_eq!(tip(OFF[0], "usual"), "usual", "desktop");
        for (file, src) in [("project_ui.rs", include_str!("project_ui.rs")), ("panels.rs", include_str!("shell/panels.rs"))] {
            assert!(src.contains("crate::web_files::tip(id, "), "{file}");
        }
    }

    #[test]
    fn the_desktop_greys_nothing() {
        assert!(!in_browser());
        assert!(EXPORT_ROWS.iter().all(|r| off(r.0).is_none()));
    }
}
