// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing set command: the dialog's options, Apply as one undo step, words in both languages.
use super::dset::{build_drawing_set, marks_to_assign, plan_drawing_set, plan_drawing_set_in, DsetDialog};
use super::*;
use crate::schedule::{self, Cat};
use ddc_io::sheets::dset_fixture::{build_into, build_unmarked_into};

fn editor(floors: usize) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    build_into(&mut ed.model, floors).unwrap();
    ed.reload().unwrap();
    ed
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
    assert_eq!(super::dset::STANDARDS, ["iso", "gost"]);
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

#[test]
fn iso_pictures() {
    let mut out = String::new();
    for code in ["en", "de", "es", "ar", "ja"] {
        let l = Lang::from_code(code);
        let mut ed = editor(2);
        ed.model.set_document_lang(Some(code)).unwrap();
        let ids = build_drawing_set(&mut ed, DsetDialog::default().options(), l).unwrap();
        for &id in &ids {
            let r = ddc_model::Revision { mark: "1".into(), date: "2026-12-03".into(), description: "Issue".into(), author: "A. Smith".into() };
            ed.model.set_revisions(id, &[r]).unwrap();
        }
        let dir = std::env::temp_dir().join(format!("ddc_iso_pics_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Print::new(None);
        p.separate = false;
        let f = dir.join(format!("{code}.pdf"));
        print_to(&ed, false, &p, &ids[1..2], &f).unwrap();
        let hex: String = std::fs::read(&f).unwrap().iter().map(|b| format!("{b:02x}")).collect();
        out += &format!("PIC {code} {hex} END\n");
    }
    panic!("\n{out}");
}
