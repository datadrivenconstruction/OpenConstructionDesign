// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Print and revision in a project without sheets: a way on, not a dead-end toast.
use super::*;

fn house(lang: Lang) -> EditorApp {
    let mut a = crate::layout_contract::app_in(lang);
    a.prefs.path = None;
    a.ed.set_mode(crate::wall_tool::Mode::Polyline);
    crate::schedule::test_room(&mut a.ed);
    a.ed.set_mode(crate::wall_tool::Mode::Select);
    with(|s| *s = Sheets::default());
    a
}

/// Every command that needs a sheet offers plan sheets and the sheet setup, in words of the
/// language, without a dash for a pause.
#[test]
fn a_command_without_sheets_offers_plan_sheets_and_a_new_sheet() {
    let mut bad = vec![];
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        for cmd in ["view.print_sheets", "data.export_pdf", "view.issue_revision"] {
            let mut a = house(lang);
            assert!(a.ed.model.sheets().unwrap().is_empty());
            a.run(cmd);
            let tag = format!("{lang:?} {cmd}");
            let Some(t) = a.sh.toasts.live.last() else {
                bad.push(format!("{tag}: no message"));
                continue;
            };
            let got: Vec<&str> = t.actions.iter().map(|x| x.command.as_str()).collect();
            if got != [PLAN_SHEETS_CMD, "view.sheet"] {
                bad.push(format!("{tag}: buttons {got:?} on {:?}", t.text));
            }
            let words = std::iter::once(t.text.as_str())
                .chain(t.details.as_deref())
                .chain(t.actions.iter().map(|x| x.label.as_str()));
            let keys = ["shv.the_project_has_no_sheets", "shv.no_sheets.why", "shv.no_sheets.make_plans", "shv.no_sheets.new_sheet"];
            for w in words {
                if w.is_empty() || keys.contains(&w) || w.contains('\u{2014}') {
                    bad.push(format!("{tag}: text {w:?}"));
                }
            }
            if t.actions.first().is_some_and(|x| !x.primary) {
                bad.push(format!("{tag}: plan sheets is not the first choice"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The first button makes a plan sheet per level, opens the first plan sheet, and printing then opens the
/// print window; the second opens the new-sheet window.
#[test]
fn plan_sheets_lead_on_to_the_print_window() {
    let mut a = house(Lang::De);
    a.run(PLAN_SHEETS_CMD);
    let sheets = a.ed.model.sheets().unwrap();
    assert!(!sheets.is_empty(), "no sheet made");
    let plan_sheet = |i: i64| {
        a.ed.model.viewports(i).unwrap().iter().any(|(_, d)| matches!(d.view, ViewRef::Plan { .. }))
    };
    let open_id = active().expect("no sheet open");
    assert!(plan_sheet(open_id), "the open sheet {open_id} holds no plan");
    let first_plan = sheets.iter().map(|s| s.0).find(|i| plan_sheet(*i));
    assert_eq!(Some(open_id), first_plan, "not the first plan sheet");
    let t = a.sh.toasts.live.last().expect("a result message");
    assert_eq!(t.command.as_deref(), Some("view.print_sheets"), "{:?}", t.text);
    a.run("view.print_sheets");
    assert!(with(|s| s.print.is_some()), "print did not open after the sheets were made");
    a.ed.undo();
    assert!(a.ed.model.sheets().unwrap().is_empty(), "the plan sheets are not one undo step");

    let mut b = house(Lang::En);
    b.run("view.sheet");
    assert!(with(|s| s.props.is_some()), "the new-sheet window did not open");
}

/// The button builds what the assistant's `create_drawing_set` with plans only builds.
#[test]
fn plan_sheets_are_the_assistants_plans_only_set() {
    let mut a = house(Lang::En);
    let mut b = house(Lang::En);
    let ids = plan_sheets_now(&mut a.ed, Lang::En).unwrap();
    let args = serde_json::json!({ "sections": false, "elevations": false, "schedules": false });
    let (o, _) = crate::ai::dset_tool::options_for(&b.ed.model, &args, "en").unwrap();
    let want = build_drawing_set(&mut b.ed, o, Lang::En).unwrap();
    let names = |ed: &Editor, v: &[i64]| -> Vec<(String, String)> {
        v.iter()
            .map(|i| ed.model.sheet(*i).map(|s| (s.number, s.name)).unwrap())
            .collect()
    };
    assert!(!ids.is_empty());
    assert_eq!(names(&a.ed, &ids), names(&b.ed, &want));
}
