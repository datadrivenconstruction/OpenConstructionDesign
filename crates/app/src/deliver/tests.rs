// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The delivery on real models: sheets in one undo step, then PDF and IFC written by the
//! existing jobs; cancel, a failure with its next step, retry.

use super::ui::{start, Review};
use super::*;
use crate::layout_contract::app_in;
use ddc_io::sheets::dset_fixture::build_into;
use ddc_ui::Lang;
use serde_json::json;
use std::time::{Duration, Instant};

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-deliver-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn finish(run: &mut Run, ed: &Editor) {
    let end = Instant::now() + Duration::from_secs(180);
    while !run.step(ed) {
        assert!(Instant::now() < end, "the run did not end: {:?}", run.rows());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn files(run: &Run, kind: Kind) -> Vec<PathBuf> {
    match &run.rows().iter().find(|r| r.kind == kind).expect("row").state {
        State::Done { files, .. } => files.clone(),
        s => panic!("{kind:?}: {s:?}"),
    }
}

fn starts_with(p: &Path, head: &[u8]) -> bool {
    std::fs::read(p).is_ok_and(|b| b.starts_with(head))
}

#[test]
fn outputs_from_the_tool_arguments() {
    let o = Outputs::from_json(&json!({"outputs": ["pdf", "ifc"]})).unwrap();
    assert_eq!(o, Outputs::defaults());
    assert_eq!(o.names(), ["pdf", "ifc"]);
    let o = Outputs::from_json(&json!({"outputs": ["ifc"], "ifc_schema": "IFC2X3"})).unwrap();
    assert!(!o.prints() && o.ifc);
    assert_eq!(o.schema, IfcSchema::Ifc2x3);
    for other in ["dwg", "dxf", "rvt"] {
        let e = Outputs::from_json(&json!({ "outputs": [other] })).unwrap_err();
        assert!(e.contains("pdf or ifc"), "{e}");
    }
    let e = Outputs::from_json(&json!({"outputs": [], "ifc_schema": "IFC5"})).unwrap_err();
    assert!(e.contains("IFC4X3"), "{e}");
    assert!(Outputs::from_json(&json!({})).is_err(), "outputs are required");
}

#[test]
fn target_defaults_and_replaces() {
    let ed = Editor::new_in_memory().unwrap();
    let t = Target::default_for(&ed);
    assert_eq!(t.stem, "project");
    assert!(t.dir.ends_with("project"), "{}", t.dir.display());
    let dir = temp_dir("names");
    std::fs::create_dir_all(&dir).unwrap();
    let t = Target {
        dir: dir.clone(),
        stem: "House".into(),
    };
    std::fs::write(dir.join("House.pdf"), b"x").unwrap();
    let o = Outputs::defaults();
    assert_eq!(t.replaces(&o), vec![dir.join("House.pdf")]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The whole manual path: one call makes the sheets as one undo step and every file follows.
#[test]
fn drawings_and_every_file_from_one_action() {
    let mut app = app_in(Lang::En);
    let made = build_into(&mut app.ed.model, 2).unwrap();
    app.ed.reload().unwrap();
    let dir = temp_dir("all");
    let mut r = Review::new(&app, false);
    r.outputs = Outputs {
        pdf: true,
        ifc: true,
        schema: IfcSchema::Ifc4x3,
    };
    r.target = Target {
        dir: dir.clone(),
        stem: "House".into(),
    };
    assert_eq!(r.blocked(&app, false), None);
    let undo0 = app.ed.undo_len();
    let mut run = start(&mut app, &r, false).unwrap();
    assert_eq!(app.ed.undo_len(), undo0 + 1, "the sheets are one undo step");
    let sheets = app.ed.model.drawing_set_sheets().unwrap().len();
    assert!(sheets >= 5, "{sheets} sheets");
    finish(&mut run, &app.ed);
    assert_eq!(run.fraction(), 1.0);
    let pdf = files(&run, Kind::Print);
    assert_eq!(pdf[0], dir.join("House.pdf"));
    assert!(starts_with(&pdf[0], b"%PDF"), "a PDF");
    let ifc = files(&run, Kind::Ifc);
    let text = std::fs::read_to_string(&ifc[0]).unwrap();
    assert!(text.contains("IFC4X3_ADD2"), "IFC4X3 header");
    let doors = text
        .lines()
        .filter_map(|l| l.split_once('=').map(|(_, r)| r.trim_start()))
        .filter(|r| r.starts_with("IFCDOOR(") || r.starts_with("IFCDOORSTANDARDCASE("))
        .count();
    assert!(doors >= made.doors, "{doors} doors in the IFC of {}", made.doors);
    assert_eq!(run.file_of(Kind::Ifc), Some(ifc[0].as_path()));
    assert!(run.retry().is_none(), "nothing to run again");
    // Undo takes the sheets back; the files stay as written
    app.ed.undo();
    assert!(app.ed.model.drawing_set_sheets().unwrap().is_empty());
    assert!(pdf[0].is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancel_before_the_first_step_writes_nothing_and_can_run_again() {
    let ed = Editor::new_in_memory().unwrap();
    let dir = temp_dir("cancel");
    let t = Target {
        dir: dir.clone(),
        stem: "x".into(),
    };
    let o = Outputs::defaults();
    let mut run = Run::start(o, t, vec![], false);
    run.cancel();
    assert!(run.step(&ed), "a cancelled run has ended");
    assert!(run.rows().iter().all(|r| r.state == State::Cancelled));
    assert!(!dir.exists(), "nothing written");
    let again = run.retry().expect("the cancelled outputs again");
    assert_eq!(again.outputs().names(), ["pdf", "ifc"]);
}

/// A failure says what to do next, in the language asked, and the rest still runs.
#[test]
fn failures_name_the_next_step_and_the_rest_runs() {
    for ru in [false, true] {
        let ed = Editor::new_in_memory().unwrap();
        let dir = temp_dir(if ru { "fail-ru" } else { "fail-en" });
        let t = Target {
            dir: dir.clone(),
            stem: "x".into(),
        };
        let o = Outputs::defaults();
        let mut run = Run::start(o, t, vec![], ru);
        finish(&mut run, &ed);
        let State::Failed(why) = &run.rows()[0].state else {
            panic!("{:?}", run.rows());
        };
        assert_eq!(why, &crate::tr_lang(ru, "deliver.err.no_sheets", &[]));
        assert!(why.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)) == ru, "{why}");
        assert!(files(&run, Kind::Ifc)[0].is_file(), "the IFC is written all the same");
        let again = run.retry().unwrap();
        assert_eq!(again.outputs().names(), ["pdf"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_folder_that_cannot_be_made_is_a_failure_with_its_reason() {
    let ed = Editor::new_in_memory().unwrap();
    let file = temp_dir("blocked");
    std::fs::write(&file, b"a file where the folder would go").unwrap();
    let t = Target {
        dir: file.join("out"),
        stem: "x".into(),
    };
    let o = Outputs::from_json(&json!({"outputs": ["ifc"]})).unwrap();
    let mut run = Run::start(o, t, vec![], false);
    finish(&mut run, &ed);
    let State::Failed(why) = &run.rows()[0].state else {
        panic!("{:?}", run.rows());
    };
    assert!(why.starts_with("Can't create the folder"), "{why}");
    let _ = std::fs::remove_file(&file);
}

#[test]
fn review_says_why_it_cannot_run() {
    let app = app_in(Lang::En);
    let mut r = Review::new(&app, false);
    r.drawings = false;
    r.outputs = Outputs::none();
    assert_eq!(r.blocked(&app, false).unwrap(), crate::tr_lang(false, "deliver.why.nothing", &[]));
    r.outputs.pdf = true;
    let want = crate::tr_lang(false, "deliver.why.no_sheets", &[]);
    assert_eq!(r.blocked(&app, false).unwrap(), want);
    r.outputs = Outputs::from_json(&json!({"outputs": ["ifc"]})).unwrap();
    assert_eq!(r.blocked(&app, false), None, "an IFC needs no sheets");
    // an empty model has no walls to draw: the drawing set says so
    r.drawings = true;
    r.dset.refresh(&app.ed, false);
    assert!(r.blocked(&app, false).is_some());
    r.brief = "  a two-storey house  ".into();
    let ask = r.ask_text(false);
    assert!(ask.starts_with("a two-storey house\n"), "{ask}");
    assert!(ask.contains("deliver_project") && ask.contains("ifc, ifc_schema IFC4X3"), "{ask}");
}

#[test]
fn defaults_follow_the_language() {
    let app = app_in(Lang::Ru);
    let ru = Review::new(&app, true);
    let en = Review::new(&app, false);
    assert_eq!(ru.dset.options().standard, "iso");
    assert_eq!(en.dset.options().standard, "iso");
    assert!(ru.drawings && ru.outputs.pdf && ru.outputs.ifc);
    assert_eq!(ru.outputs.schema, IfcSchema::Ifc4x3);
}

#[test]
fn files_of_an_earlier_run_are_replaced_only_after_a_second_press() {
    let app = app_in(Lang::En);
    let dir = temp_dir("again");
    std::fs::create_dir_all(&dir).unwrap();
    let mut r = Review::new(&app, false);
    r.target = Target { dir: dir.clone(), stem: "House".into() };
    assert!(!r.hold_for_agreement(), "nothing to replace: runs at once");
    std::fs::write(dir.join("House.pdf"), b"x").unwrap();
    assert!(r.hold_for_agreement(), "the first press only names the files");
    assert!(!r.asks_before_replacing());
    assert!(!r.hold_for_agreement(), "the second press runs");
    r.target.stem = "Other".into();
    std::fs::write(dir.join("Other.pdf"), b"x").unwrap();
    assert!(r.hold_for_agreement(), "another folder or name asks again");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another project opens after the first sheet: PDF and IFC are still those of the first one.
#[test]
fn a_project_replaced_during_the_delivery_gets_no_file_of_its_own() {
    let mut app = app_in(Lang::En);
    app.ed = Editor::start_project().unwrap();
    build_into(&mut app.ed.model, 2).unwrap();
    app.ed.reload().unwrap();
    app.ed.model.add_level("of the first project", 60.0).unwrap();
    // the title blocks print these: with both given no sheet has an empty field
    let mut info = app.ed.model.project_info().unwrap();
    (info.address, info.client) = ("Main Street 1".into(), "Example Housing Ltd".into());
    app.ed.model.set_project_info(&info).unwrap();
    let dir = temp_dir("swap");
    let mut r = Review::new(&app, false);
    r.outputs = Outputs::defaults();
    r.target = Target {
        dir: dir.clone(),
        stem: "House".into(),
    };
    let mut run = start(&mut app, &r, false).unwrap();
    let sheets = app.ed.model.drawing_set_sheets().unwrap().len();
    let work = app.ed.project.work_path().unwrap().to_path_buf();
    assert!(!run.step(&app.ed), "more than one step");
    app.ed.new_project().unwrap();
    assert!(work.exists(), "the delivery still reads it");
    assert!(app.ed.model.drawing_set_sheets().unwrap().is_empty());
    finish(&mut run, &app.ed);
    let pdf = std::fs::read(&files(&run, Kind::Print)[0]).unwrap();
    let page = b"<< /Type /Page /";
    let pages = pdf.windows(page.len()).filter(|w| w == page).count();
    assert!(pages == sheets && sheets > 2, "{pages} pages of {sheets} sheets");
    match &run.rows()[0].state {
        State::Done { note: Some(n), .. } => {
            assert!(!n.contains('\n'), "every sheet printed, nothing to report: {n}");
            assert!(!n.contains(".writing-"), "names the folder of the files, not the one they were written in: {n}");
        }
        s => panic!("{s:?}"),
    }
    let ifc = std::fs::read_to_string(&files(&run, Kind::Ifc)[0]).unwrap();
    assert!(ifc.contains("of the first project"), "the IFC of the old project");
    assert!(!run.can_retry(&app.ed));
    assert!(!work.exists(), "goes with the delivery");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The IFC worker has not opened the file yet when another project opens.
#[test]
fn a_project_replaced_before_the_ifc_worker_starts_is_still_delivered() {
    let mut ed = Editor::start_project().unwrap();
    ed.model.add_level("of the first project", 9.0).unwrap();
    let dir = temp_dir("swap-ifc");
    let o = Outputs {
        pdf: false,
        ifc: true,
        schema: IfcSchema::Ifc4x3,
    };
    let t = Target {
        dir: dir.clone(),
        stem: "House".into(),
    };
    let go = Arc::new(std::sync::atomic::AtomicBool::new(false));
    crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
    let mut run = Run::start(o, t, vec![], false);
    assert!(!run.step(&ed));
    ed.new_project().unwrap();
    go.store(true, std::sync::atomic::Ordering::Relaxed);
    finish(&mut run, &ed);
    let ifc = std::fs::read_to_string(&files(&run, Kind::Ifc)[0]).unwrap();
    assert!(ifc.contains("of the first project"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The sheets of a print under way keep the units it began with, whatever the next project uses.
#[test]
fn a_print_keeps_its_units_when_a_project_with_other_units_opens() {
    use crate::sheet_view::{Print, PrintRun};
    use crate::units::Units;
    let mut app = app_in(Lang::En);
    app.ed = Editor::start_project().unwrap();
    build_into(&mut app.ed.model, 2).unwrap();
    app.ed.reload().unwrap();
    let mut r = Review::new(&app, false);
    r.outputs = Outputs::defaults();
    let made = temp_dir("units-set");
    r.target = Target {
        dir: made.clone(),
        stem: "House".into(),
    };
    start(&mut app, &r, false).unwrap();
    let ids: Vec<i64> = sheets_to_print(&app.ed).into_iter().take(4).collect();
    assert!(ids.len() > 2);
    let mut p = Print::new(None);
    p.svg = true;
    let print = |ed: &mut Editor, tag: &str, swap: bool| {
        let dir = temp_dir(tag);
        std::fs::create_dir_all(&dir).unwrap();
        let mut run = PrintRun::start(ed, &p, &ids, &dir.join("set.pdf"));
        if swap {
            assert!(!run.step(ed));
            ed.new_project().unwrap();
            ed.set_units(Units::Metric);
        }
        let end = std::time::Instant::now() + std::time::Duration::from_secs(300);
        while !run.step(ed) {
            assert!(std::time::Instant::now() < end, "the print did not end");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let done = run.finish(false);
        assert!(done.clean && !done.cancelled, "{}", done.report);
        let mut svg: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        svg.retain(|f| f.extension().is_some_and(|e| e == "svg"));
        svg.sort();
        let texts: Vec<String> = svg.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(texts.len(), ids.len());
        texts
    };
    let metric = print(&mut app.ed, "units-m", false);
    app.ed.set_units(Units::Imperial);
    let feet = print(&mut app.ed, "units-ft", false);
    assert!(metric != feet, "the sheets show units");
    let swapped = print(&mut app.ed, "units-swap", true);
    for (k, (a, b)) in feet.iter().zip(&swapped).enumerate() {
        assert!(a == b, "sheet {k} changed with the new project");
    }
    app.ed.set_units(Units::Metric);
    let _ = std::fs::remove_dir_all(&made);
}

/// A file of an earlier delivery stays without its tick, also one that appears between the card
/// and the writing; with the tick it is replaced.
#[test]
fn an_existing_file_is_replaced_only_when_ticked() {
    let mut app = app_in(Lang::En);
    // an empty model never replaces a file that holds something: there is a wall to export
    app.ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(5.0, 0.0))]);
    let dir = temp_dir("keep");
    let t = Target { dir: dir.clone(), stem: "House".into() };
    let o = Outputs { pdf: false, ..Outputs::defaults() };
    let mine = dir.join("House.ifc");
    let mut run = Run::start(o, t.clone(), vec![], false);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&mine, b"mine").unwrap();
    finish(&mut run, &app.ed);
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
    let new = files(&run, Kind::Ifc);
    assert_eq!(new, [dir.join("House (2).ifc")]);
    assert!(starts_with(&new[0], b"ISO-10303-21"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing else is left");
    let mut run = Run::start(o, t, vec![], false).replacing(Replace { pdf: false, ifc: true });
    finish(&mut run, &app.ed);
    assert_eq!(files(&run, Kind::Ifc), [mine.clone()]);
    assert!(starts_with(&mine, b"ISO-10303-21"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An empty model is refused over a file with content: said in words, not by the catalog key.
#[test]
fn an_empty_model_over_a_file_says_why_in_words() {
    let app = app_in(Lang::En);
    let dir = temp_dir("empty");
    let t = Target { dir: dir.clone(), stem: "House".into() };
    let mine = dir.join("House.ifc");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&mine, b"mine").unwrap();
    let o = Outputs { pdf: false, ..Outputs::defaults() };
    let mut run = Run::start(o, t, vec![], false).replacing(Replace { pdf: false, ifc: true });
    finish(&mut run, &app.ed);
    let State::Failed(why) = &run.rows()[0].state else {
        panic!("{:?}", run.rows());
    };
    assert_eq!(why, &crate::tr_lang(false, "deliver.err.empty_over_full", &[]));
    assert!(why.contains(' ') && !why.contains("save_guard") && !why.contains("empty_over_full"), "{why}");
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tick_is_good_only_for_the_files_it_was_given_for() {
    let t = |stem: &str| Target { dir: PathBuf::from("d"), stem: stem.into() };
    let mut ticks = Ticks::default();
    ticks.at(&t("a")).pdf = true;
    assert!(ticks.at(&t("a")).pdf);
    assert!(!ticks.at(&t("b")).pdf);
    assert!(!ticks.at(&t("a")).pdf, "back to the first files asks again");
}

#[test]
fn a_move_that_fails_leaves_no_empty_file() {
    let dir = temp_dir("move");
    std::fs::create_dir_all(&dir).unwrap();
    let want = dir.join("House.pdf");
    assert!(take_name(&dir.join("not-there"), &want).is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A folder of an earlier run may hold the only copy of a file its error named.
#[test]
fn a_later_run_keeps_the_folder_of_an_earlier_one() {
    let app = app_in(Lang::En);
    let dir = temp_dir("stuck");
    let left = dir.join(format!(".writing-{}-ifc-0", std::process::id()));
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("House.ifc"), b"written").unwrap();
    let o = Outputs { pdf: false, ..Outputs::defaults() };
    let mut run = Run::start(o, Target { dir: dir.clone(), stem: "House".into() }, vec![], false);
    finish(&mut run, &app.ed);
    assert_eq!(files(&run, Kind::Ifc), [dir.join("House.ifc")]);
    assert_eq!(std::fs::read(left.join("House.ifc")).unwrap(), b"written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_apply_that_writes_files_waits_for_the_run_in_progress() {
    let mut app = app_in(Lang::En);
    let t = Target { dir: temp_dir("busy"), stem: "House".into() };
    let going = Run::start(Outputs::defaults(), t, vec![], false);
    super::ui::with(|s| s.run = Some(going));
    assert!(super::ui::holds_apply(&mut app, Some(Outputs::defaults())));
    assert!(!super::ui::holds_apply(&mut app, Some(Outputs::none())), "no files: applied as ever");
    assert!(!super::ui::holds_apply(&mut app, None));
    super::ui::with(|s| s.run = None);
    assert!(!super::ui::holds_apply(&mut app, Some(Outputs::defaults())));
}
