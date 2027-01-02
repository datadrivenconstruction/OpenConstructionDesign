// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A new project, real pointer and key events: a family is chosen from the picker or the ribbon
//! menu, placed, exchanged and undone; loading it is part of the same undo step.

use super::*;
use crate::editor::{Editor, Sel};
use crate::shell::fam_pick_view::rect_of;
use crate::shell::EditorApp;
use crate::wall_tool::Event as Draw;
use ddc_geom::v2;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};

struct Hand {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    /// Every text of the last frame.
    drawn: Vec<String>,
}

fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

impl Hand {
    /// A new project with one 8 m wall along x.
    fn new() -> Hand {
        crate::layout_contract::own_folder();
        let mut a = EditorApp::new(Editor::new_as_app().unwrap(), None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.prefs.path = None;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut h = Hand { a, ctx, t: 1.0, drawn: vec![] };
        h.settle(8);
        h.a.run("arch.wall");
        h.a.ed.handle(Draw::Click(v2(-1.0, 0.0)));
        h.a.ed.handle(Draw::Move(v2(1.0, 0.02)));
        for c in "8000".chars() {
            h.a.ed.handle(Draw::Char(c));
        }
        h.a.ed.handle(Draw::Key(crate::wall_tool::Key::Enter));
        h.key(Key::Escape, Modifiers::NONE);
        h.key(Key::Escape, Modifiers::NONE);
        assert_eq!(h.a.ed.walls.len(), 1, "{:?}", h.a.ed.status);
        h
    }

    fn frame_m(&mut self, events: Vec<Event>, mods: Modifiers) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1366.0, 768.0),
            )),
            time: Some(self.t),
            modifiers: mods,
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let out = self.ctx.run(input, |c| a.ui(c, None));
        self.drawn.clear();
        out.shapes.iter().for_each(|s| texts(&s.shape, &mut self.drawn));
    }

    fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.frame_m(vec![], Modifiers::NONE);
        }
    }

    fn click(&mut self, p: Pos2) {
        let btn = |pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame_m(vec![Event::PointerMoved(p)], Modifiers::NONE);
        self.frame_m(vec![btn(true)], Modifiers::NONE);
        self.frame_m(vec![btn(false)], Modifiers::NONE);
        self.settle(4);
    }

    fn key(&mut self, k: Key, mods: Modifiers) {
        let ev = |pressed| Event::Key {
            key: k,
            physical_key: Some(k),
            pressed,
            repeat: false,
            modifiers: mods,
        };
        self.frame_m(vec![ev(true)], mods);
        self.frame_m(vec![ev(false)], mods);
        self.settle(3);
    }

    fn undo(&mut self) {
        self.key(Key::Z, Modifiers::COMMAND);
    }

    /// The ribbon button of `cmd`: its icon starts the tool.
    fn ribbon(&mut self, cmd: &str) {
        let r = ddc_ui::widgets::ribbon::button_rect(&self.ctx, cmd)
            .unwrap_or_else(|| panic!("no button {cmd}"));
        self.click(egui::pos2(r.center().x, r.top() + 12.0));
    }

    /// Types `query` into the picker's search field, clicks the family's row, then the size.
    fn choose(&mut self, query: &str, label: &str) {
        let (search, ..) = rect_of(&self.ctx, "search").expect("the picker is shown without another click");
        self.click(search.center());
        self.key(Key::A, Modifiers::COMMAND);
        self.frame_m(vec![Event::Text(query.into())], Modifiers::NONE);
        self.settle(3);
        let family = label.split(" : ").next().unwrap_or(label);
        let row = self.reach(family);
        self.click(row.center());
        let chip = self.reach(label);
        self.click(chip.center());
    }

    /// The rect of a row or chip, the list turned with the wheel until it is shown whole.
    fn reach(&mut self, what: &str) -> egui::Rect {
        for _ in 0..60 {
            let (r, _, whole) = rect_of(&self.ctx, what).unwrap_or_else(|| panic!("not drawn: {what}"));
            if whole {
                return r;
            }
            let (search, ..) = rect_of(&self.ctx, "search").expect("the picker is shown");
            let over = egui::pos2(search.center().x, search.bottom() + 40.0);
            let down = if r.center().y > over.y { -40.0 } else { 40.0 };
            let wheel = Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, down),
                modifiers: Modifiers::NONE,
            };
            self.frame_m(vec![Event::PointerMoved(over), wheel], Modifiers::NONE);
            self.settle(8);
        }
        panic!("the wheel never shows {what} whole: {:?}", rect_of(&self.ctx, what));
    }

    fn plan(&mut self, x: f64, y: f64) {
        let p = self.a.plan.screen_of(v2(x, y)).expect("the plan was drawn");
        self.click(p);
    }

    fn families(&self) -> Vec<String> {
        self.a
            .ed
            .model
            .families()
            .unwrap()
            .into_iter()
            .map(|f| f.1)
            .collect()
    }

    fn loaded(&self, name: &str) -> bool {
        self.families().iter().any(|f| f == name)
    }

    /// Family and type of the only opening.
    fn opening(&self) -> (String, String) {
        assert_eq!(self.a.ed.openings.len(), 1, "{:?}", self.a.ed.status);
        let t = self
            .a
            .ed
            .model
            .opening_type(self.a.ed.openings[0].id)
            .unwrap()
            .expect("typed fill");
        let q = "SELECT f.name, t.name FROM comp_type t JOIN comp_family f ON f.id=t.family WHERE t.id=?1";
        self.a
            .ed
            .model
            .sql()
            .query_row(q, [t], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
    }

    fn select_opening(&mut self) {
        self.key(Key::Escape, Modifiers::NONE);
        self.key(Key::Escape, Modifiers::NONE);
        let id = self.a.ed.openings[0].id;
        let mid = self.a.ed.openings[0].along + self.a.ed.openings[0].width / 2.0;
        self.plan(-1.0 + mid, 0.0);
        assert_eq!(
            self.a.ed.selection,
            vec![Sel::Opening(id)],
            "{:?}",
            self.a.ed.status
        );
    }
}

fn place_exchange_undo(cmd: &str, first: (&str, &str), second: (&str, &str)) {
    let mut h = Hand::new();
    let label = |f: (&str, &str)| format!("{} : {}", f.0, f.1);
    let before = h.families();
    assert!(!h.loaded(first.0) && !h.loaded(second.0));

    h.ribbon(cmd);
    h.choose(first.0, &label(first));
    assert_eq!(h.families(), before, "choosing loads nothing");
    let depth = h.a.ed.undo_depth();
    h.plan(3.0, 0.0);
    assert_eq!(h.opening(), (first.0.to_string(), first.1.to_string()));
    assert_eq!(h.a.ed.undo_depth(), depth + 1, "one undo step");
    h.undo();
    assert!(h.a.ed.openings.is_empty(), "{:?}", h.a.ed.status);
    assert_eq!(
        h.families(),
        before,
        "undo takes the loaded family with the element"
    );

    h.ribbon(cmd);
    h.choose(first.0, &label(first));
    h.plan(3.0, 0.0);
    h.select_opening();
    let shown = rect_of(&h.ctx, "search").is_some_and(|(_, sides, whole)| sides && whole);
    assert!(shown, "a selected element offers the families without scrolling");
    let depth = h.a.ed.undo_depth();
    h.choose(second.0, &label(second));
    assert_eq!(h.opening(), (second.0.to_string(), second.1.to_string()));
    assert_eq!(h.a.ed.undo_depth(), depth + 1, "one undo step");
    h.undo();
    assert_eq!(h.opening(), (first.0.to_string(), first.1.to_string()));
    assert!(!h.loaded(second.0), "{:?}", h.families());
    assert!(h.loaded(first.0));
}

#[test]
fn the_chosen_family_is_in_view_after_the_list_reorders() {
    let mut h = Hand::new();
    h.ribbon("arch.window");
    let items = list(&h.a.ed.model, h.a.ed.cache_key(), Scope::Window);
    let last = items.last().expect("window families").family.clone();
    let row = h.reach(&last);
    // the list is scrolled down; the family chosen there moves to the top of it
    h.click(row.center());
    h.settle(10);
    let marked = rect_of(&h.ctx, "current");
    assert!(marked.is_some_and(|(_, _, whole)| whole), "{last} chosen, the marked row: {marked:?}");
}

#[test]
fn a_window_is_chosen_placed_exchanged_and_undone() {
    place_exchange_undo(
        "arch.window",
        ("Casement Window 2 Lights", "1500x1400"),
        ("Casement Window 1 Light", "600x600"),
    );
}

#[test]
fn a_door_is_chosen_placed_exchanged_and_undone() {
    place_exchange_undo(
        "arch.door",
        ("Single Swing Door", "900x2100"),
        ("Sliding Door", "1600x2100"),
    );
}

#[test]
fn furniture_is_chosen_placed_and_undone_with_its_family() {
    let mut h = Hand::new();
    let before = h.families();
    h.a.run("arch.component");
    h.settle(4);
    let chair = list(&h.a.ed.model, h.a.ed.cache_key(), Scope::All)
        .iter()
        .find(|i| i.family == "Chair")
        .cloned()
        .expect("a built-in chair");
    h.choose("Chair", &chair.label());
    assert_eq!(h.families(), before, "choosing loads nothing");
    let depth = h.a.ed.undo_depth();
    h.plan(2.0, 2.0);
    assert!(h.loaded("Chair"), "{:?}", h.a.ed.status);
    assert_eq!(h.a.ed.undo_depth(), depth + 1, "one undo step");
    h.undo();
    assert_eq!(h.families(), before);
    assert_eq!(
        h.a.prefs.recent_families.first(),
        Some(&chair.label()),
        "the last used leads the next list"
    );
}

#[test]
fn the_menu_without_loaded_families_lists_the_library_and_a_click_takes_it() {
    let mut h = Hand::new();
    for (cmd, scope) in [("arch.window", Scope::Window), ("arch.door", Scope::Door)] {
        let items = list(&h.a.ed.model, h.a.ed.cache_key(), scope);
        assert!(
            items.iter().all(|i| i.type_id.is_none()),
            "a new project has no door or window families"
        );
        assert!(items.len() >= 7, "{cmd}: {}", items.len());
        assert_eq!(
            h.a.type_choices(&h.ctx.clone(), cmd).len(),
            items.len() + 3,
            "{cmd}: all, the library row, one to load and one to start"
        );
    }
    let first = list(&h.a.ed.model, h.a.ed.cache_key(), Scope::Window)[0].clone();
    let r = ddc_ui::widgets::ribbon::button_rect(&h.ctx, "arch.window").unwrap();
    // a small button has its caret at the side
    h.click(egui::pos2(r.right() - 6.0, r.center().y));
    h.settle(6);
    let id = id_of(&first);
    let row = ddc_ui::widgets::ribbon::button_rect(&h.ctx, &format!("arch.window#type{id}"))
        .expect("the row is drawn");
    h.click(row.center());
    assert_eq!(h.a.ed.otool.ty.like, Some(id));
    h.plan(3.0, 0.0);
    assert_eq!(h.opening(), (first.family.clone(), first.ty.clone()));
}

#[test]
fn the_picker_opens_with_the_tool_also_when_properties_are_closed() {
    let mut h = Hand::new();
    h.a.prefs.props_open = false;
    h.settle(20);
    assert!(rect_of(&h.ctx, "search").is_none(), "closed without a tool");
    h.ribbon("arch.window");
    h.settle(20);
    assert!(rect_of(&h.ctx, "search").is_some(), "seen at once");
    assert!(!h.a.prefs.props_open, "the setting stays");
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Escape, Modifiers::NONE);
    h.settle(20);
    assert!(rect_of(&h.ctx, "search").is_none(), "closed again with the tool");
}

#[test]
fn a_folded_picker_leaves_the_panel_to_the_view() {
    let mut h = Hand::new();
    h.a.prefs.props_open = true;
    let scale = h.a.sh.cat.t("view_props.scale");
    let seen = |h: &Hand| h.drawn.iter().any(|t| t.trim_end_matches(':') == scale);
    h.settle(20);
    assert!(seen(&h), "the view's rows without a tool: {:?}", h.drawn);
    h.ribbon("arch.window");
    h.settle(20);
    assert!(rect_of(&h.ctx, "search").is_some() && !seen(&h), "the list takes their place");
    h.a.prefs.fam_pick_closed = true;
    h.settle(20);
    assert!(rect_of(&h.ctx, "search").is_none(), "folded");
    assert!(seen(&h), "the view's rows are back: {:?}", h.drawn);
}

#[test]
fn the_menu_names_a_family_as_the_picker_does() {
    let mut h = Hand::new();
    h.a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::De);
    let mut other = 0;
    for (cmd, scope) in [("arch.window", Scope::Window), ("arch.door", Scope::Door)] {
        let items = list(&h.a.ed.model, h.a.ed.cache_key(), scope);
        let rows = h.a.type_choices(&h.ctx.clone(), cmd);
        for it in items.iter() {
            let label = crate::shell::panels::library_win::family_label(&h.a.sh.cat, &it.family);
            let row = rows.iter().find(|r| r.id == id_of(it)).unwrap();
            assert_eq!(row.name, format!("{label}: {}", it.ty));
            other += usize::from(label != it.family);
        }
    }
    assert!(other > 0, "no family has a German name");
}

#[test]
fn a_size_in_a_type_name_reads_in_order_in_every_right_to_left_language() {
    let m = ddc_model::Model::open(":memory:").unwrap();
    for &lang in ddc_ui::Lang::ALL.iter().filter(|l| l.is_rtl()) {
        for scope in [Scope::Window, Scope::Door] {
            for it in list(&m, (0, 3), scope).iter() {
                let drawn = ddc_ui::rtl::display_for(&it.menu_name(lang), true).into_owned();
                assert!(drawn.contains(&it.ty), "{lang:?}: {} is drawn as {drawn}", it.ty);
            }
        }
    }
}

/// Family rows of `scope` shown whole at 1366x768; none may stick out sideways.
fn shown(h: &Hand, scope: Scope, lang: ddc_ui::Lang) -> (Vec<String>, usize) {
    let mut families: Vec<String> = list(&h.a.ed.model, h.a.ed.cache_key(), scope).iter().map(|i| i.family.clone()).collect();
    families.dedup();
    let whole = |what: &str| {
        rect_of(&h.ctx, what).is_some_and(|(r, sides, whole)| {
            assert!(sides, "{lang:?} {scope:?}: {what} is cut at the side: {r:?}");
            whole
        })
    };
    let at = |what: &str| rect_of(&h.ctx, what).map(|r| r.0);
    assert!(whole("simple"), "{lang:?} {scope:?}: the plain fill leads the list: {:?}", at("simple"));
    if scope == Scope::Window {
        assert!(whole("roof"), "{lang:?}: the line about roof windows is not seen with the list: {:?}", at("roof"));
    }
    let hidden = families.iter().filter(|f| !whole(f)).map(|f| format!("{f} {:?}", at(f))).collect();
    (hidden, families.len())
}

#[test]
fn every_window_and_door_family_is_seen_at_once_and_none_is_cut_off_in_any_language() {
    for &lang in ddc_ui::Lang::ALL {
        for (cmd, scope) in [("arch.window", Scope::Window), ("arch.door", Scope::Door)] {
            let mut h = Hand::new();
            h.a.sh.cat = ddc_ui::i18n::Catalog::new(lang);
            h.settle(4);
            h.a.run(cmd);
            h.settle(30);
            let (hidden, families) = shown(&h, scope, lang);
            assert!(families >= 6 && hidden.is_empty(), "{lang:?} {cmd}: of {families} families not whole: {hidden:?}");
        }
    }
}

#[test]
fn a_click_without_touching_the_picker_places_the_plain_door_and_window() {
    for (cmd, plain, ty) in [
        ("arch.window", "Window Fixed", crate::opening_tool::OpeningType::window()),
        ("arch.door", "Door Single", crate::opening_tool::OpeningType::door()),
    ] {
        let mut h = Hand::new();
        h.ribbon(cmd);
        h.settle(20);
        let (marked, ..) = rect_of(&h.ctx, "current").unwrap_or_else(|| panic!("{cmd}: nothing marked"));
        assert_eq!(Some(marked), rect_of(&h.ctx, "simple").map(|r| r.0), "{cmd}");
        h.plan(3.0, 0.0);
        assert_eq!(h.opening().0, plain, "{cmd}");
        let o = h.a.ed.openings[0];
        assert_eq!((o.width, o.height, o.sill), (ty.width, ty.height, ty.sill), "{cmd}");
    }
}

#[test]
fn a_typed_width_applies_to_the_chosen_family_which_the_next_tool_takes_again() {
    let mut h = Hand::new();
    h.ribbon("arch.window");
    h.choose("Fixed Window", &format!("Fixed Window : {}", list(&h.a.ed.model, h.a.ed.cache_key(), Scope::Window).iter().find(|i| i.family == "Fixed Window").unwrap().ty));
    h.a.ed.otool.ty.width = 1.1;
    h.plan(3.0, 0.0);
    assert_eq!(h.opening().0, "Fixed Window");
    assert!((h.a.ed.openings[0].width - 1.1).abs() < 1e-9, "{}", h.a.ed.openings[0].width);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Escape, Modifiers::NONE);
    h.ribbon("arch.window");
    h.settle(10);
    assert_eq!(rect_of(&h.ctx, "current").map(|r| r.0), rect_of(&h.ctx, "Fixed Window").map(|r| r.0));
}

#[test]
fn arrows_and_enter_take_a_family_from_the_search_field_and_escape_leaves() {
    let mut h = Hand::new();
    h.ribbon("arch.window");
    h.settle(20);
    let (search, ..) = rect_of(&h.ctx, "search").expect("the picker is shown");
    h.click(search.center());
    h.frame_m(vec![Event::Text("Fixed".into())], Modifiers::NONE);
    h.settle(3);
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.key(Key::Enter, Modifiers::NONE);
    let like = h.a.ed.otool.ty.like.expect("Enter takes the row the arrow went to");
    assert_eq!(crate::fam_pick::held(Some(like)).map(|l| l.family), Some("Fixed Window".into()));
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.a.ed.opening_mode, "Escape ends the tool");
}

#[test]
fn a_family_the_project_has_is_neither_listed_twice_nor_overwritten() {
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let def = ddc_model::library_source("Fixed Window").unwrap();
    let renamed = def.replace("family Fixed Window", "family My Window");
    let id = m.load_family(&renamed).unwrap();
    assert_eq!(
        ensure_family(&mut m, "Fixed Window", def).unwrap(),
        id,
        "the same uid is the same family"
    );
    assert_eq!(m.family_def(id).unwrap(), {
        let again = ensure_family(&mut m, "My Window", def).unwrap();
        m.family_def(again).unwrap()
    });
    assert_eq!(m.families().unwrap().len(), 1);
    let items = list(&m, (0, 1), Scope::Window);
    assert!(items
        .iter()
        .any(|i| i.family == "My Window" && i.type_id.is_some()));
    assert!(items.iter().all(|i| i.family != "Fixed Window"));
}

#[test]
fn the_picker_of_a_tool_leads_to_a_family_made_from_words() {
    let mut h = Hand::new();
    h.ribbon("arch.door");
    let (r, sides, whole) = rect_of(&h.ctx, "create").expect("the picker offers it");
    assert!(sides && whole, "{r:?}");
    h.click(r.center());
    let lib = crate::shell::panels::browser::with(|s| s.library.as_ref().and_then(|l| l.category.clone()));
    assert_eq!(lib.as_deref(), Some("door"));
}

#[test]
fn thumbnails_take_the_colours_of_the_materials() {
    let items = list(
        &ddc_model::Model::open(":memory:").unwrap(),
        (0, 2),
        Scope::Window,
    );
    let w = items.iter().find(|i| i.family == "Fixed Window").unwrap();
    let px = colored_rgba(&w.fam, &w.fam.types[0].values, 64).unwrap();
    // glass lets the background through: some covered pixels are not opaque
    assert!(
        px.chunks(4).any(|p| p[3] > 0 && p[3] < 255),
        "no see-through pixel"
    );
    let grey = px.chunks(4).filter(|p| p[3] == 255).any(|p| p[2] >= p[0]);
    assert!(grey, "a PVC frame is not the old brown");
}
