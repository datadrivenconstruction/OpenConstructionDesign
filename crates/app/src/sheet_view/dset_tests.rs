// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing set command: the dialog's options, Apply as one undo step, words in both languages.
use super::dset::{build_drawing_set, marks_to_assign, plan_drawing_set, plan_drawing_set_in, DsetDialog};
use super::*;
use crate::schedule::{self, Cat};
use ddc_io::sheets::dset_fixture::{build_into, build_unmarked_into};
use ddc_io::sheets::dset_samples::Sample;
use ddc_io::sheets::{DsetOptions, Stage};

fn editor(floors: usize) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    build_into(&mut ed.model, floors).unwrap();
    ed.reload().unwrap();
    ed
}

/// The preview comes from another thread: the window keeps its height when it arrives.
#[test]
fn the_preview_takes_the_same_room_before_and_after_it_is_there() {
    let ctx = ddc_ui::theme::headless_ctx();
    let rows = |n: usize| Some(Ok(("line".to_string(), (0..n).map(|k| (k.to_string(), "Plan".to_string())).collect())));
    let heights: Vec<f32> = [None, rows(1), rows(60), Some(Err("no levels".to_string()))]
        .iter()
        .map(|p| {
            let mut h = 0.0;
            for _ in 0..2 {
                let _ = ctx.run(egui::RawInput::default(), |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        h = ui.scope(|ui| super::dset::preview_ui(ui, false, p.as_ref())).response.rect.height();
                    });
                });
            }
            h
        })
        .collect();
    assert!(heights[0] > 50.0 && heights.iter().all(|h| (h - heights[0]).abs() < 0.5), "{heights:?}");
}

#[test]
fn default_dialog_asks_for_everything_on_gost() {
    let o = DsetDialog::default().options();
    assert!(o.plans && o.sections && o.elevations && o.schedules);
    assert_eq!(
        (o.scale, o.paper.as_deref(), o.standard.as_str()),
        (None, None, "iso")
    );
}

#[test]
fn title_blocks_list_the_international_one_first() {
    assert_eq!(super::dset::STANDARDS, ["iso", "gost", "us"]);
    assert_eq!(DsetDialog::for_lang(false).options().standard, "iso");
    assert_eq!(DsetDialog::for_lang(true).options().standard, "iso");
}

/// A project saved with the GOST block opens with it; the next new sheet is ISO.
#[test]
fn an_old_project_keeps_its_gost_title_block() {
    let path = std::env::temp_dir().join(format!("ddc-old-gost-{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.to_str().unwrap();
    let id = {
        let mut m = ddc_model::Model::open(p).unwrap();
        let mut d = SheetDef::new("A-1", "Plan");
        d.standard = "gost".into();
        m.add_sheet(&d).unwrap()
    };
    let m = ddc_model::Model::open(p).unwrap();
    assert_eq!(m.sheet(id).unwrap().standard, "gost");
    drop(m);
    let _ = std::fs::remove_file(&path);
    assert_eq!(SheetDef::new("A-2", "Plan").standard, "iso");
}

/// What the dialog and the assistant take in `ed` when nobody names a block.
fn block_of(ed: &Editor) -> String {
    let dialog = DsetDialog::for_project(&ed.model).options().standard;
    for ui in ["en", "ru"] {
        let o = crate::ai::dset_tool::options_for(&ed.model, &serde_json::json!({}), ui).unwrap().0;
        assert_eq!(o.standard, dialog, "{ui}");
    }
    dialog
}

fn add_with(ed: &mut Editor, number: &str, standard: &str) {
    let mut d = SheetDef::new(number, "Plan");
    d.standard = standard.into();
    ed.model.add_sheet(&d).unwrap();
}

#[test]
fn a_set_in_a_gost_project_starts_with_gost() {
    let mut ed = editor(1);
    add_with(&mut ed, "X-1", "gost");
    assert_eq!(block_of(&ed), "gost");
}

#[test]
fn a_set_in_a_mixed_project_takes_the_most_used_block() {
    let mut ed = editor(1);
    add_with(&mut ed, "X-1", "gost");
    add_with(&mut ed, "X-2", "iso");
    assert_eq!(block_of(&ed), "iso", "a tie: the newest sheet");
    add_with(&mut ed, "X-3", "gost");
    assert_eq!(block_of(&ed), "gost", "two of three");
    add_with(&mut ed, "X-4", "iso");
    assert_eq!(block_of(&ed), "iso", "a tie: the newest sheet");
    add_with(&mut ed, "X-5", "gost");
    add_with(&mut ed, "X-6", "gost");
    add_with(&mut ed, "X-7", "iso");
    assert_eq!(block_of(&ed), "gost", "the most used, not the newest");
}

#[test]
fn a_set_applied_on_the_us_block_stays_us() {
    let mut ed = editor(1);
    let o = DsetOptions { standard: "us".into(), ..DsetDialog::default().options() };
    let ids = crate::with_test_lang(false, || super::dset::build_drawing_set(&mut ed, o, false)).unwrap();
    assert!(!ids.is_empty() && ids.iter().all(|&i| ed.model.sheet(i).unwrap().standard == "us"));
    assert_eq!(block_of(&ed), "us", "the dialog and the assistant keep it");
}

#[test]
fn a_set_in_a_project_without_sheets_takes_iso() {
    let ed = editor(1);
    assert!(ed.model.sheets().unwrap().is_empty());
    assert_eq!(block_of(&ed), "iso");
}

#[test]
fn undo_of_the_only_sheet_brings_iso_back() {
    let mut ed = editor(1);
    add_with(&mut ed, "X-1", "gost");
    assert_eq!(block_of(&ed), "gost");
    ed.model.undo().unwrap();
    assert!(ed.model.sheets().unwrap().is_empty());
    assert_eq!(block_of(&ed), "iso");
}

/// The window of a new project without sheets, whatever the interface language.
#[test]
fn the_window_of_a_new_project_starts_with_iso() {
    for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
        crate::with_test_locale(lang, || {
            let ed = Editor::new_in_memory_in(lang).unwrap();
            assert!(ed.model.sheets().unwrap().is_empty());
            assert_eq!(DsetDialog::for_project(&ed.model).options().standard, "iso", "{lang:?}");
        });
    }
}

/// A project saved with GOST sheets and opened again, whatever the interface language.
#[test]
fn the_window_of_an_old_gost_project_starts_with_gost() {
    let path = std::env::temp_dir().join(format!("ddc-gost-window-{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.to_str().unwrap();
    {
        let mut m = ddc_model::Model::open(p).unwrap();
        for n in ["A-1", "A-2"] {
            let mut d = SheetDef::new(n, "Plan");
            d.standard = "gost".into();
            m.add_sheet(&d).unwrap();
        }
    }
    let m = ddc_model::Model::open(p).unwrap();
    for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
        crate::with_test_locale(lang, || {
            assert_eq!(DsetDialog::for_project(&m).options().standard, "gost", "{lang:?}");
        });
    }
    drop(m);
    let _ = std::fs::remove_file(&path);
}

/// Every sheet of the demo set is ISO.
#[test]
fn the_demo_sheets_take_the_iso_title_block() {
    let mut ed = editor(2);
    let names = crate::create_names::SheetDemoNames::new(&ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En));
    super::build_demo(&mut ed, &names).unwrap();
    let got: Vec<_> = ed.model.sheets().unwrap().into_iter().map(|s| ed.model.sheet(s.0).unwrap().standard).collect();
    assert!(got.len() >= 2 && got.iter().all(|s| s == "iso"), "{got:?}");
}

#[test]
fn command_builds_the_set_in_one_undo_step() {
    let mut ed = editor(2);
    let before = ed.model.sheets().unwrap().len();
    let ids = crate::with_test_lang(false, || build_drawing_set(&mut ed, DsetDialog::default().options(), false)).unwrap();
    assert!(ids.len() >= 5, "{ids:?}");
    let first = ed.model.sheet(ids[0]).unwrap();
    assert_eq!(first.number, "A-1");
    ed.undo();
    assert_eq!(ed.model.sheets().unwrap().len(), before, "one undo step");
}

#[test]
fn sheet_words_follow_the_language_asked() {
    let ed = editor(1);
    let o = DsetDialog::default().options();
    let en = plan_drawing_set(&ed, &o, false).unwrap();
    let ru = plan_drawing_set(&ed, &o, true).unwrap();
    assert_eq!(en.plan.sheets.len(), ru.plan.sheets.len());
    assert_eq!(en.plan.sheets[0].def.number, "A-1");
    assert_eq!(ru.plan.sheets[0].def.number, "\u{0410}\u{0420}-1");
    let cyr = |s: &str| s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c));
    assert!(en.plan.sheets.iter().all(|s| !cyr(&s.def.name)));
    assert!(ru.plan.sheets.iter().all(|s| cyr(&s.def.name)));
    let words = |p: &io::Planned| p.plan.sheets.iter().map(|s| (s.def.number.clone(), s.def.name.clone())).collect::<Vec<_>>();
    assert_eq!(words(&en), words(&plan_drawing_set_in(&ed, &o, Lang::En).unwrap()));
    assert_eq!(words(&ru), words(&plan_drawing_set_in(&ed, &o, Lang::Ru).unwrap()));
    for l in [Lang::Ja, Lang::Ar, Lang::De] {
        let p = plan_drawing_set_in(&ed, &o, l).unwrap();
        assert_eq!(p.plan.sheets.len(), en.plan.sheets.len(), "{l:?}");
        assert_ne!(words(&p), words(&en), "{l:?} sheet words are English");
    }
}

/// Doors and windows the set marks by type read the same in the door and window schedules
/// as on their tags, and one undo takes the marks back with the sheets.
#[test]
fn type_marks_reach_the_schedules_and_undo_with_the_set() {
    let mut ed = Editor::new_in_memory().unwrap();
    build_unmarked_into(&mut ed.model, 2).unwrap();
    ed.reload().unwrap();
    let before = marks_to_assign(&ed).unwrap();
    assert!(before > 0);
    crate::with_test_lang(false, || build_drawing_set(&mut ed, DsetDialog::default().options(), false)).unwrap();
    assert_eq!(marks_to_assign(&ed).unwrap(), 0);
    for (cat, want) in [(Cat::Doors, "D1"), (Cat::Windows, "W1")] {
        // the set's sheets carry the building-wide schedules; the editor stays on its seed level
        let tb = schedule::build_building(&ed, cat);
        let k = tb.cols.iter().position(|c| c.key == "mark").unwrap();
        assert!(!tb.rows.is_empty());
        for r in &tb.rows {
            let shown = schedule::fmt(&r.vals[k], tb.cols[k].kind, ed.tool.units);
            let tag = ed.model.mark(ddc_model::TagHost::Opening(r.id)).unwrap();
            assert_eq!(
                (shown.as_str(), tag.as_str()),
                (want, want),
                "{cat:?} {}",
                r.id
            );
        }
    }
    ed.undo();
    assert_eq!(
        marks_to_assign(&ed).unwrap(),
        before,
        "marks undone with the set"
    );
}

/// A sample building in the editor with the set of `stage`, made as the dialog makes it.
fn sample_set(s: Sample, stage: Stage, lang: &str) -> (Editor, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    ddc_io::sheets::dset_samples::sample_into(&mut ed.model, s).unwrap();
    ed.model.set_document_lang(Some(lang)).unwrap();
    ed.reload().unwrap();
    let issue = Some(ddc_model::Revision {
        mark: "A".into(),
        date: "2026-01-15".into(),
        description: "Issue".into(),
        author: "AB".into(),
    });
    let o = DsetOptions { stage, issue, standard: "iso".into(), ..Default::default() };
    let ids = crate::with_test_lang(false, || build_drawing_set(&mut ed, o, false)).unwrap();
    (ed, ids)
}

/// With the schedules the editor really prints, read before the set writes its marks: nothing on
/// any sheet of any sample lies on something else, leaves the frame or loses rows.
#[test]
fn no_two_items_of_any_sheet_of_the_sample_sets_overlap() {
    let mut bad = vec![];
    for s in Sample::ALL {
        for (stage, lang) in [(Stage::Basic, "en"), (Stage::Permit, "de"), (Stage::Construction, "en")] {
            let (ed, ids) = sample_set(s, stage, lang);
            let r = check_doc_set(&ed, &ids).unwrap();
            assert!(r.schedules > 3, "{}: {} schedules", s.key(), r.schedules);
            for (what, v) in [("overlap", &r.overlaps), ("outside", &r.outside), ("build", &r.warnings)] {
                if !v.is_empty() {
                    bad.push(format!("{} {} {lang} {what}: {v:?}", s.key(), stage.key()));
                }
            }
            let quick = audit_tables(&ed, &ids).unwrap();
            if !quick.is_empty() {
                bad.push(format!("{} {} {lang}: {quick:?}", s.key(), stage.key()));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A room gets a long name after the set was made: its schedule wraps beside its neighbour.
#[test]
fn a_schedule_that_grows_wraps_and_stays_off_the_next_one() {
    let (mut ed, ids) = sample_set(Sample::Office, Stage::Construction, "en");
    let name = "Meeting room with a terrace and a small kitchen";
    let id: i64 = ed.model.sql().query_row("SELECT min(id) FROM room", [], |r| r.get(0)).unwrap();
    let wide = |ed: &Editor| schedule_table(ed, "rooms").unwrap().rows.iter().flatten().any(|c| c == name);
    ed.model.sql().execute("UPDATE room SET name=?1 WHERE id=?2", (name, id)).unwrap();
    ed.reload().unwrap();
    assert!(wide(&ed), "the schedule has the new name");
    let r = check_doc_set(&ed, &ids).unwrap();
    assert!(r.overlaps.is_empty() && r.outside.is_empty(), "{:?} {:?}", r.overlaps, r.outside);
}

/// The total line of a schedule stands in the box the sheet reserved for it, with the sums of
/// its quantity columns, while the schedule itself stays one row per element.
#[test]
fn a_schedule_footer_with_its_sums_stands_inside_its_box() {
    let (ed, ids) = sample_set(Sample::Office, Stage::Construction, "en");
    let mut footers = 0;
    for id in &ids {
        let c = compose_doc(&ed, *id).unwrap();
        let boxes: Vec<[f64; 4]> = c.placed.iter().filter(|q| matches!(q.kind, PlacedKind::Schedule(_))).map(|q| q.rect).collect();
        for (_, m) in &c.drawing.marks {
            let Mark::Text { s, pos, .. } = m else { continue };
            if !s.starts_with("Total: ") {
                continue;
            }
            footers += 1;
            let inside = boxes.iter().any(|r| pos[0] >= r[0] - 1e-6 && pos[0] <= r[0] + r[2] + 1e-6 && pos[1] >= r[1] - 1e-6 && pos[1] <= r[1] + r[3] + 1e-6);
            assert!(inside, "sheet {id}: footer {s:?} at {pos:?} outside {boxes:?}");
        }
    }
    assert!(footers > 0, "the set prints its totals");
    let rows = schedule_table(&ed, "walls").unwrap().rows.len();
    let printed = printed_table(&ed, "walls").unwrap();
    assert_eq!(printed.rows.len(), rows + 1, "one footer under the elements");
    assert!(printed.rows.last().unwrap()[0].starts_with("Total: "), "{:?}", printed.rows.last());
}

/// A table put on another one is found by the full check and by the quick one after a set.
#[test]
fn the_check_names_a_table_that_lies_on_another() {
    let (mut ed, ids) = sample_set(Sample::Office, Stage::Permit, "en");
    let cover = ids[0];
    let places = ed.model.schedule_places(cover).unwrap();
    let (id, mut p) = places.last().cloned().unwrap();
    p.pos = places[0].1.pos;
    ed.model.delete_schedule_place(id).unwrap();
    ed.model.add_schedule_place(&p).unwrap();
    ed.reload().unwrap();
    let full = audit_drawings(&ed, &[], Lang::En, &mut |_, _| true).unwrap();
    for (what, v) in [("full", full.findings), ("quick", audit_tables(&ed, &ids).unwrap())] {
        assert!(v.iter().any(|f| f.code == "overlap"), "{what}: {v:?}");
    }
}

/// A stair 3.06 m high keeps its tread of 0.3 m and cannot be built: the row of the check leads to it.
#[test]
fn a_row_of_the_check_leads_to_the_stair_that_cannot_be_built() {
    let mut ed = Editor::new_in_memory().unwrap();
    let z = ed.elevation;
    let top = ed.model.add_level("Top", z + 2.9).unwrap();
    let spec = ddc_model::StairSpec { tread: Some(0.3), ..ddc_model::StairSpec::straight(ed.level, top, (40.0, 30.0), 0.0) };
    let stair = ed.model.add_stair(&spec).unwrap();
    ed.model.update_level(top, "Top", z + 3.06).unwrap();
    let sheet = ed.model.add_sheet(&ddc_model::SheetDef::new("1", "Plan")).unwrap();
    let view = ddc_model::ViewRef::Plan { level: ed.level, cut: ddc_model::DEFAULT_CUT };
    ed.model
        .add_viewport(&ddc_model::ViewportDef { sheet, view, scale: 50.0, center: (170.0, 170.0), crop: None, title: String::new() })
        .unwrap();
    ed.reload().unwrap();
    let r = audit_drawings(&ed, &[sheet], Lang::En, &mut |_, _| true).unwrap();
    let mut rows = super::dset::found_of(&r, Lang::En);
    rows.retain(|f| f.1.is_some());
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].1, Some(("stair", stair)));
    assert!(rows[0].0.contains(&format!("Stair #{stair}: ")), "{rows:?}");
    let mut a = EditorApp::new(ed, None, "test".into());
    a.plan.center = ddc_geom::v2(-50.0, -50.0);
    a.show_warning("stair", stair);
    assert_eq!(a.ed.selection, vec![crate::editor::structx::sel("stair", stair).unwrap()]);
    let c = a.plan.center;
    assert!((40.0..=44.4).contains(&c.x) && (29.0..=31.5).contains(&c.y), "plan not on the stair: {c:?}");
}

/// The dialog's Apply lays the set out off the UI thread: the call is back at once and the task
/// card shows it; done, the set is written in one undo step; cancelled, the model is as it was.
#[test]
fn the_dialog_apply_runs_off_the_ui_thread_and_a_cancel_writes_nothing() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::time::{Duration, Instant};
    for cancel in [false, true] {
        let mut a = EditorApp::new(editor(2), None, "test".into());
        let before = a.ed.model.content_hash().unwrap();
        let (sheets, undo) = (a.ed.model.sheets().unwrap().len(), a.ed.undo_len());
        let go = Arc::new(AtomicBool::new(false));
        crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
        let t = Instant::now();
        assert!(super::dset::start_drawing_set(&mut a, DsetDialog::default().options(), 0));
        // the worker is held until `go`: a set laid out on the UI thread would have changed the model here
        assert_eq!(a.ed.model.content_hash().unwrap(), before, "the UI thread laid out the set");
        assert_eq!((a.ed.model.sheets().unwrap().len(), a.ed.undo_len()), (sheets, undo));
        assert!(a.export_job.is_some(), "the set runs as a job");
        let v = crate::shell::tasks_ui::current(&a).expect("the card shows the set");
        assert_eq!(v.title, "dset.dlg.title");
        assert!(v.cancellable);
        if cancel {
            crate::shell::tasks_ui::cancel(&mut a);
        }
        go.store(true, Relaxed);
        while a.export_job.is_some() {
            assert!(t.elapsed() < Duration::from_secs(120), "the set never ended");
            crate::export_job::pump(&mut a);
            std::thread::sleep(Duration::from_millis(2));
        }
        if cancel {
            assert_eq!(a.ed.model.content_hash().unwrap(), before, "a cancel writes nothing");
            assert_eq!((a.ed.model.sheets().unwrap().len(), a.ed.undo_len()), (sheets, undo));
        } else {
            assert!(a.ed.model.sheets().unwrap().len() >= sheets + 5, "{:?}", a.ed.status);
            assert_eq!(a.ed.undo_len(), undo + 1, "one undo step");
        }
    }
}

/// The dialog's preview is laid out off the UI thread: the frame is back at once and the card
/// shows it; done, the sheet list is there; cancelled, it says so and the model is as it was.
#[test]
fn the_dialog_preview_runs_off_the_ui_thread_and_cancels() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::time::{Duration, Instant};
    for cancel in [true, false] {
        let a = EditorApp::new(editor(2), None, "test".into());
        let mut a = a;
        let before = (a.ed.model.content_hash().unwrap(), a.ed.model.change_head(), a.ed.undo_len());
        let mut d = DsetDialog::default();
        let go = Arc::new(AtomicBool::new(false));
        crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
        let t = Instant::now();
        super::dset::refresh_off_thread(&a, &mut d);
        // the worker is held until `go`: a preview laid out in the frame would already be there
        assert!(d.sheet_count().is_none() && d.preview_error().is_none(), "the frame laid out the preview");
        let v = crate::shell::tasks_ui::current(&a).expect("the card shows the preview");
        assert_eq!((v.title, v.cancellable), ("dset.dlg.title", true));
        if cancel {
            crate::shell::tasks_ui::cancel(&mut a);
        }
        go.store(true, Relaxed);
        while d.sheet_count().is_none() && d.preview_error().is_none() {
            assert!(t.elapsed() < Duration::from_secs(120), "the preview never ended");
            std::thread::sleep(Duration::from_millis(2));
            super::dset::refresh_off_thread(&a, &mut d);
        }
        let after = (a.ed.model.content_hash().unwrap(), a.ed.model.change_head(), a.ed.undo_len());
        assert_eq!(after, before, "the preview only reads the model");
        if cancel {
            assert_eq!(d.preview_error(), Some(crate::tr("job.cancelled", &[]).as_str()));
        } else {
            assert!(d.sheet_count().unwrap() >= 5, "{:?}", d.preview_error());
        }
        assert!(crate::shell::tasks_ui::current(&a).is_none(), "the card is gone");
    }
}

/// A schedule on a sheet counts its rows from one, holds every opening of the model and has no
/// column that only repeats an id or one phase.
#[test]
fn a_printed_schedule_is_numbered_and_holds_what_the_model_has() {
    let (ed, _) = sample_set(Sample::Office, Stage::Construction, "en");
    for (key, table) in [("doors", "opening WHERE kind='door'"), ("windows", "opening WHERE kind='window'"), ("rooms", "room")] {
        let n: i64 = ed.model.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap();
        let t = schedule_table(&ed, key).unwrap();
        assert_eq!(t.rows.len() as i64, n, "{key}");
        for (k, r) in t.rows.iter().enumerate() {
            assert_eq!(r[0], (k + 1).to_string(), "{key}");
            assert_eq!(r.len(), t.header.len(), "{key}");
        }
        for gone in ["Phase created", "Phase demolished", "Wall"] {
            assert!(!t.header.iter().any(|h| h == gone), "{key}: {:?}", t.header);
        }
    }
}

/// The words on sheet `id` as the canvas draws it.
fn words(ed: &Editor, id: i64) -> Vec<String> {
    let c = compose_doc(ed, id).unwrap();
    let all = c.drawing.marks.into_iter();
    all.filter_map(|(_, m)| match m {
        io::Mark::Text { s, .. } => Some(s),
        _ => None,
    })
    .collect()
}

/// From a model to the handed-over files, then a changed plan and a second issue.
#[test]
fn a_drawing_set_is_made_issued_changed_and_issued_again() {
    let mut ed = editor(2);
    ed.model
        .sql()
        .execute("INSERT INTO prop(kind, ref, key, value, unit) VALUES ('project_info', 0, 'client', 'Acme', '')", [])
        .unwrap();
    let options = || DsetDialog::default().options();
    let ids = build_drawing_set(&mut ed, options(), Lang::En).unwrap();
    let sheets = ed.model.sheets().unwrap();
    let numbers: std::collections::BTreeSet<&str> = sheets.iter().map(|s| s.1.number.as_str()).collect();
    assert_eq!(numbers.len(), sheets.len(), "numbers are unique");
    let cover = ids.iter().copied().find(|i| {
        ed.model.schedule_places(*i).unwrap().iter().any(|p| p.1.schedule.starts_with(io::SHEET_LIST))
    });
    let cover = cover.expect("a sheet with the list of drawings");
    let plans: std::collections::BTreeSet<String> = sheets
        .iter()
        .filter(|s| s.1.fields.get(ddc_model::DSET_FIELD).is_some_and(|k| k.starts_with("plan:")))
        .flat_map(|s| ed.model.viewports(s.0).unwrap())
        .map(|v| format!("{}", v.1.scale))
        .collect();
    assert_eq!(plans.len(), 1, "plans of all levels at one scale: {plans:?}");
    assert!(levels_off_sheets(&ed).is_empty());
    for id in &ids {
        assert!(words(&ed, *id).iter().any(|w| w.contains("Acme")), "the project data is on every title block");
    }
    let rev = |d: &str| Revision { mark: String::new(), date: "01.02.27".into(), description: d.into(), author: "AB".into() };
    ed.model.issue_revision(&ids, &rev("First issue")).unwrap();
    assert!(doc_pdf(&ed, &ids).unwrap().starts_with(b"%PDF"));
    assert_eq!(io::model_to_dwg(&ed.model, sheets.clone()).unwrap().sheets, sheets.len());

    // a new floor: no sheet shows it until the set is run again
    ed.level = ed.model.add_level("Added", 30.0).unwrap();
    ed.reload().unwrap();
    crate::modify_tools::ann_edit::tests::room_with_tag(&mut ed);
    assert_eq!(levels_off_sheets(&ed), ["Added"]);
    let again = build_drawing_set(&mut ed, options(), Lang::En).unwrap();
    assert!(levels_off_sheets(&ed).is_empty());
    ed.model.issue_revision(&again, &rev("Second issue")).unwrap();
    assert_eq!(ed.model.revisions(cover).unwrap().len(), 2, "the first issue stays on the sheet");
    let listed = words(&ed, cover);
    for (id, def) in ed.model.sheets().unwrap() {
        assert!(listed.contains(&def.number), "sheet {id} {} is not in the list of drawings", def.number);
    }
}

#[test]
fn the_drawing_set_window_leads_to_the_project_data() {
    with(|s| *s = Sheets::default());
    let ctx = ddc_ui::theme::headless_ctx();
    let mut d = DsetDialog::default();
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>| {
        time += 0.05;
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 1600.0)));
        let full = ctx.run(egui::RawInput { screen_rect, time: Some(time), events, ..Default::default() }, |c| {
            egui::CentralPanel::default().show(c, |ui| d.controls(ui, false));
        });
        full.shapes
            .into_iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), c.shape.visual_bounding_rect().center())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    frame(vec![]);
    let seen = frame(vec![]);
    let words = msg(false, "sheets.project.open", &[]);
    let at = seen.iter().find(|t| t.0 == words).expect("the button").1;
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(vec![egui::Event::PointerMoved(at)]);
    frame(vec![button(true)]);
    frame(vec![button(false)]);
    assert!(with(|s| s.open_project));
}

/// The second project is as fresh as the first: its change head says nothing.
#[test]
fn a_set_started_in_another_project_leaves_this_one_unchanged() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::time::Duration;
    let mut a = EditorApp::new(editor(2), None, "test".into());
    let go = Arc::new(AtomicBool::new(false));
    crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
    assert!(super::dset::start_drawing_set(&mut a, DsetDialog::default().options(), 0));
    a.ed.replace_model(editor(2).model).unwrap();
    let before = (a.ed.model.content_hash().unwrap(), a.ed.model.sheets().unwrap().len(), a.ed.undo_len());
    go.store(true, Relaxed);
    for _ in 0..60_000 {
        if a.export_job.is_none() {
            break;
        }
        crate::export_job::pump(&mut a);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(a.export_job.is_none());
    assert_eq!((a.ed.model.content_hash().unwrap(), a.ed.model.sheets().unwrap().len(), a.ed.undo_len()), before);
}
