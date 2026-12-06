// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The schedule table in the shell: it closes, shows its rows' elements in the view, stores its
//! tab as a schedule view and reopens one; the assistant's card goes the same way.

use crate::editor::Sel;
use crate::schedule::{views, Cat};
use crate::shell::EditorApp;
use ddc_geom::v2;
use ddc_ui::Lang;

fn app_in(lang: Lang) -> EditorApp {
    crate::shot_press::set_screenshot_mode(true);
    let mut a = crate::layout_contract::app_in(lang);
    a.prefs.path = None;
    a.ed.set_mode(crate::wall_tool::Mode::Polyline);
    crate::schedule::test_room(&mut a.ed);
    a.ed.set_mode(crate::wall_tool::Mode::Select);
    a
}

#[test]
fn the_table_closes_back_to_the_layout_before_it() {
    let mut a = app_in(Lang::En);
    assert_eq!(a.layout, "classic");
    assert!(!a.table_shown());
    assert!(a.run("data.table"));
    assert!(a.table_shown());
    a.close_table();
    assert_eq!(a.layout, "classic");
    assert!(!a.table_shown(), "the close button hides the table");
}

#[test]
fn show_in_the_view_selects_the_rows_elements_and_frames_them() {
    let mut a = app_in(Lang::En);
    let w = a.ed.walls[0].id;
    a.ed.selection.clear();
    a.plan.center = v2(500.0, 500.0);
    a.plan.scale = 0.01;
    a.show_rows(vec![Sel::Wall(w)]);
    assert_eq!(a.ed.selection, vec![Sel::Wall(w)]);
    assert!((a.plan.center - v2(500.0, 500.0)).len() > 100.0, "the view moved to the wall");
    assert!(a.plan.scale > 0.01, "and zoomed in");
    // a row without an element (a total) changes nothing
    a.show_rows(vec![]);
    assert_eq!(a.ed.selection, vec![Sel::Wall(w)]);
}

#[test]
fn a_tab_saved_from_the_table_is_a_view_the_browser_reopens() {
    let mut a = app_in(Lang::En);
    a.table.cat = Cat::Walls;
    a.save_table_view();
    let defs = views::list(&a.ed);
    assert_eq!(defs.len(), 1, "one schedule view in the project");
    let k = views::key(&defs[0]);
    assert_eq!(a.table.open_view.as_ref().map(|v| v.0.clone()), Some(k.clone()));
    // another tab leaves the view; opening it from the browser comes back to walls
    a.table.cat = Cat::Doors;
    a.table.open_view = None;
    a.set_layout("classic");
    a.open_schedule_view(&k);
    assert_eq!(a.table.cat, Cat::Walls);
    assert!(a.table_shown(), "opening a view shows the table");
    assert_eq!(a.table.open_view.as_ref().map(|v| v.0.clone()), Some(k.clone()));
    a.table_view_head();
    assert_eq!(a.table.view_head, Some((defs[0].name.clone(), false)), "as stored");
    // undoing the view closes it in the table
    a.ed.undo();
    a.table_view_head();
    assert!(a.table.open_view.is_none() && a.table.view_head.is_none());
}

#[test]
fn deleting_an_open_view_leaves_the_table_plain() {
    let mut a = app_in(Lang::En);
    a.table.cat = Cat::Walls;
    a.save_table_view();
    let k = a.table.open_view.clone().unwrap().0;
    a.delete_schedule_view(&k);
    assert!(views::list(&a.ed).is_empty());
    assert!(a.table.open_view.is_none());
}

#[test]
fn the_assistants_schedule_opens_as_one_view_however_often() {
    let mut a = app_in(Lang::En);
    let p = crate::schedule::ui::preset::Preset {
        cat: Cat::Walls,
        columns: vec!["id".into(), "len".into()],
        group: vec![],
        sort: Some(("len".into(), false)),
        filters: vec![],
        subtotals: true,
    };
    a.open_preset_view(&p, "Wall lengths");
    a.open_preset_view(&p, "Wall lengths");
    let defs = views::list(&a.ed);
    assert_eq!(defs.len(), 1, "the same layout is the same view");
    assert_eq!(defs[0].name, "Wall lengths");
    assert_eq!(a.table.cat, Cat::Walls);
    assert!(a.table_shown());
}

/// A German interface gets German column headers and a German view name.
#[test]
fn german_interface_german_headers_and_view_name() {
    crate::with_test_locale(Lang::De, || {
        let mut a = app_in(Lang::De);
        a.table.cat = Cat::Walls;
        a.save_table_view();
        let tb = a.table.table.as_ref().expect("the walls table");
        let ty = tb.cols.iter().find(|c| c.key == "type").unwrap();
        assert_eq!(ty.title, crate::schedule::tl(Lang::De, "sched.col.type"));
        let name = views::list(&a.ed)[0].name.clone();
        assert_eq!(name, Cat::Walls.title_in(Lang::De));
    });
}

/// At 1366 px, with the browser open beside a schedule view, the category tabs beside the view
/// bar keep their whole names: the strip scrolls instead of cutting them.
fn tabs_whole_at_1366(lang: Lang) {
    let mut a = app_in(lang);
    assert!(a.run("data.table"));
    a.sched_demo("save").unwrap();
    let id = egui::Id::new(("sched.tabs.1366", format!("{lang:?}")));
    let screen = (1366.0, 768.0);
    // the first frame folds the browser to its rail for lack of room; its key opens it over that
    crate::with_test_locale(lang, || crate::layout_contract::probe_on(id, screen, |ctx| a.ui(ctx, None)));
    assert!(a.run("ui.panel.browser"));
    let p = crate::with_test_locale(lang, || {
        crate::layout_contract::probe_on(id, screen, |ctx| a.ui(ctx, None))
    });
    let head = ddc_ui::rtl::display(&a.sh.cat.t("browser.views").to_uppercase()).into_owned();
    assert!(p.text.contains(&head), "{lang:?}: the browser is open");
    let titles: Vec<String> =
        crate::with_test_locale(lang, || Cat::ALL.iter().filter(|c| c.basic()).map(|c| c.title()).collect());
    for t in &titles {
        let tab = p.controls.iter().find(|c| c.label.starts_with(t.as_str()));
        let tab = tab.unwrap_or_else(|| panic!("{lang:?}: no tab {t:?}"));
        let shown = ddc_ui::rtl::display(&tab.label).into_owned();
        let cut = p.elided.iter().any(|e| *e == tab.label || *e == shown);
        assert!(!cut, "{lang:?}: tab {:?} is cut ({:?})", tab.label, p.elided);
    }
}

#[test]
fn german_tabs_are_whole_at_1366() {
    tabs_whole_at_1366(Lang::De);
}

#[test]
fn arabic_tabs_are_whole_at_1366() {
    tabs_whole_at_1366(Lang::Ar);
}
