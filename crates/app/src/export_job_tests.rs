// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn app() -> EditorApp {
    let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
    a.ed.commit_walls(vec![
        (ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0)),
        (ddc_geom::v2(6.0, 0.0), ddc_geom::v2(6.0, 4.0)),
    ]);
    a
}

fn held() -> Arc<AtomicBool> {
    let go = Arc::new(AtomicBool::new(false));
    HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
    go
}

fn until_done(a: &mut EditorApp) {
    let t = Instant::now();
    while a.export_job.is_some() {
        assert!(t.elapsed() < Duration::from_secs(60), "the export never ended");
        pump(a);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn glb(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ddc-export-test-{tag}-{}.glb", std::process::id()))
}

fn gltf_into(path: PathBuf) -> impl FnOnce(&mut Editor, &Arc<Progress>) -> Result<std::thread::ThreadId, String> {
    move |ed, c| {
        let e = crate::gltf_export::build_ctl(ed, "t", Some(c))?;
        c.phase("save.stage.write", 0.85, 1.0);
        ddc_io::gltf::write_glb_file(&e.gltf, &path)?;
        Ok(std::thread::current().id())
    }
}

/// The UI thread only starts the export: the call is back at once, the card shows the job, the
/// bodies are built and written on another thread, and the result comes back to this one.
#[test]
fn an_export_returns_at_once_and_builds_off_the_ui_thread() {
    let mut a = app();
    let p = glb("bg");
    let go = held();
    let got: Arc<std::sync::Mutex<Option<Result<std::thread::ThreadId, String>>>> = Default::default();
    let put = got.clone();
    let started = start(&mut a, Some("model.glb".into()), gltf_into(p.clone()), move |_a, r| {
        *put.lock().unwrap() = Some(r);
    });
    assert!(started);
    // the worker is held until `go`: an export built on the UI thread would have its result and file here
    assert!(a.export_job.is_some(), "the export runs as a job");
    assert!(got.lock().unwrap().is_none() && !p.exists(), "the UI thread built the export");
    let v = crate::shell::tasks_ui::current(&a).expect("the status bar has the export");
    assert_eq!((v.title, v.file.as_deref()), ("job.title.export", Some("model.glb")));
    assert!(v.cancellable);
    assert!(!start(&mut a, None, gltf_into(glb("second")), |_a, _r: Result<_, String>| {}), "one export at a time");
    go.store(true, Ordering::Relaxed);
    until_done(&mut a);
    let r = got.lock().unwrap().take().expect("finished on the UI thread");
    assert_ne!(r.expect("written"), std::thread::current().id(), "built off the UI thread");
    assert!(std::fs::metadata(&p).is_ok_and(|m| m.len() > 100));
    let _ = std::fs::remove_file(&p);
}

/// Cancel while the worker builds: nothing is written, nothing is reported as done, and the
/// project is exactly as it was.
#[test]
fn a_cancelled_export_writes_nothing_and_leaves_the_model_as_it_was() {
    let mut a = app();
    let before = a.ed.model.content_hash().unwrap();
    let (head, undo) = (a.ed.model.change_head(), a.ed.undo_len());
    let p = glb("cancel");
    let go = held();
    let called = Arc::new(AtomicBool::new(false));
    let c2 = called.clone();
    assert!(start(&mut a, None, gltf_into(p.clone()), move |_a, _r| c2.store(true, Ordering::Relaxed)));
    crate::shell::tasks_ui::cancel(&mut a);
    assert!(crate::shell::tasks_ui::current(&a).is_some_and(|v| v.cancelling));
    go.store(true, Ordering::Relaxed);
    until_done(&mut a);
    assert!(!called.load(Ordering::Relaxed), "a cancelled export reports no file");
    assert_eq!(a.ed.status.as_deref(), Some(a.sh.cat.t("job.cancelled").as_str()));
    assert!(!p.exists());
    assert_eq!(a.ed.model.content_hash().unwrap(), before);
    assert_eq!((a.ed.model.change_head(), a.ed.undo_len()), (head, undo));
}

/// Units switched around a cancelled export: the next export has the new units, and undoing the
/// switch takes back that model step only, not the walls before it.
#[test]
fn units_switched_after_a_cancelled_export_reach_the_next_one_and_undo_alone() {
    use crate::units::Units;
    type Seen = (Units, Option<String>);
    fn exported(a: &mut EditorApp) -> Seen {
        let got: Arc<std::sync::Mutex<Option<Result<Seen, String>>>> = Default::default();
        let put = got.clone();
        let units = |ed: &mut Editor, _: &Arc<Progress>| -> Result<Seen, String> {
            Ok((ed.tool.units, ed.model.display_units().map_err(|e| e.to_string())?))
        };
        assert!(start(a, None, units, move |_a, r| *put.lock().unwrap() = Some(r)));
        until_done(a);
        let r = got.lock().unwrap().take();
        r.expect("finished").expect("exported")
    }
    let mut a = app();
    let (walls, steps) = (a.ed.model.content_hash().unwrap(), a.ed.undo_len());
    let p = glb("units");
    let go = held();
    assert!(start(&mut a, None, gltf_into(p.clone()), |_a, _r| {}));
    crate::shell::tasks_ui::cancel(&mut a);
    go.store(true, Ordering::Relaxed);
    until_done(&mut a);
    assert!(!p.exists());

    assert!(a.ed.set_project_units(Units::Imperial));
    let switched = a.ed.model.content_hash().unwrap();
    assert_eq!(a.ed.undo_len(), steps + 1);
    assert_eq!(exported(&mut a), (Units::Imperial, Some("imperial".into())));
    a.ed.undo();
    assert_eq!(a.ed.model.content_hash().unwrap(), walls, "the units are back and the walls stay");
    assert_eq!(a.ed.undo_len(), steps);
    assert_eq!(exported(&mut a), (Units::Metric, None));
    a.ed.redo();
    assert_eq!(a.ed.model.content_hash().unwrap(), switched);
    assert_eq!(exported(&mut a), (Units::Imperial, Some("imperial".into())));

    // shown in metric while imperial is stored: the switch back to imperial writes nothing
    a.ed.set_units(Units::Metric);
    assert!(a.ed.set_project_units(Units::Imperial));
    a.ed.undo();
    assert_eq!(a.ed.tool.units, Units::Metric);
    assert_eq!(a.ed.model.content_hash().unwrap(), switched, "no model step of another command is undone");
}

/// The build counts levels on the shared reporter and its share only rises.
#[test]
fn an_export_counts_levels_and_its_share_only_rises() {
    let mut a = app();
    let p = glb("levels");
    let go = held();
    assert!(start(&mut a, None, gltf_into(p.clone()), |_a, _r| {}));
    let mut seen = vec![];
    let mut last = 0.0f32;
    go.store(true, Ordering::Relaxed);
    let t = Instant::now();
    while let Some(v) = view(&a) {
        assert!(t.elapsed() < Duration::from_secs(60));
        assert!(v.fraction >= last, "{} < {last}", v.fraction);
        last = v.fraction;
        if seen.last() != Some(&v.stage) {
            seen.push(v.stage);
        }
        pump(&mut a);
        std::thread::sleep(Duration::from_millis(1));
    }
    // before the worker's first phase the reporter shows its own start
    assert!(seen.iter().all(|s| STAGES.contains(s) || *s == "job.stage.start"), "{seen:?}");
    assert!(std::fs::metadata(&p).is_ok());
    let _ = std::fs::remove_file(&p);
}

/// Another project opens before the worker copied the file: the export is of the first one.
#[test]
fn a_project_replaced_before_the_worker_starts_is_still_exported() {
    let mut a = app();
    a.ed = Editor::start_project().unwrap();
    a.ed.model.add_level("of the first project", 9.0).unwrap();
    let work = a.ed.project.work_path().unwrap().to_path_buf();
    let go = held();
    let got: Arc<std::sync::Mutex<Option<Result<Vec<String>, String>>>> = Default::default();
    let put = got.clone();
    let names = |ed: &mut Editor, _: &Arc<Progress>| -> Result<Vec<String>, String> {
        Ok(ed.model.level_list().map_err(|e| e.to_string())?.into_iter().map(|l| l.1).collect())
    };
    assert!(start(&mut a, None, names, move |_a, r| *put.lock().unwrap() = Some(r)));
    a.ed.new_project().unwrap();
    assert!(work.exists(), "the export still needs it");
    assert!(work.with_extension("ddc.discard").exists(), "holds nothing to save");
    go.store(true, Ordering::Relaxed);
    until_done(&mut a);
    let names = got.lock().unwrap().take().unwrap().unwrap();
    assert!(names.iter().any(|n| n == "of the first project"), "{names:?}");
    assert!(!work.exists() && !work.with_extension("ddc.discard").exists(), "goes with the export");
}
