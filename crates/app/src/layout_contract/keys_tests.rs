// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Windows by keyboard: Tab reaches every control in reading order; and what the windows for
//! wall types, sheets, layers and tags keep and where their columns stand.

use super::*;
use std::cell::{Cell, RefCell};

type Frame<'a> = &'a mut dyn FnMut(&egui::Context);

thread_local! {
    /// While set, every probed window is walked with Tab: how many, and what was wrong.
    static WALKS: RefCell<Option<(usize, Vec<String>)>> = const { RefCell::new(None) };
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    let e = |pressed| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    vec![e(true), e(false)]
}

fn click(at: egui::Pos2) -> [Vec<egui::Event>; 3] {
    let b = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    [vec![egui::Event::PointerMoved(at)], vec![b(true)], vec![b(false)]]
}

/// Called by `probe_on`; does nothing unless [`walked`] asked for it.
pub(super) fn walk(ctx: &egui::Context, th: &mut Theme, id: egui::Id, screen: (f32, f32), p: &Probe, frame: Frame) {
    if WALKS.with(|w| w.borrow().is_none()) {
        return;
    }
    let live: std::collections::HashSet<u64> = ctx.viewport(|v| {
        let w = &v.prev_pass.widgets;
        let on = |r: &&egui::WidgetRect| r.enabled && r.sense.is_focusable();
        w.layer_ids().flat_map(|l| w.get_layer(l)).filter(on).map(|r| r.id.value()).collect()
    });
    // what lies under a question belongs to another layer and takes no input
    let own = |(c, l): &(&Control, &Option<egui::LayerId>)| {
        p.inner.is_none_or(|w| w.expand(40.0).contains(c.rect.center()) && l.is_none_or(|l| l.id == id))
    };
    let all = std::iter::zip(&p.controls, &p.ctl_layer).filter(own).map(|(c, _)| c);
    let want: Vec<&Control> = all.filter(|c| live.contains(&c.id) && !c.clipped_out).collect();
    // by name as well: a control may get another automatic id once something before it changes
    let mut order: Vec<Control> = vec![];
    if let Some(f) = ctx.memory(|m| m.focused()) {
        ctx.memory_mut(|m| m.surrender_focus(f));
    }
    for _ in 0..2 * live.len() + 2 {
        pass_on(ctx, th, id, screen, key(egui::Key::Tab), &mut *frame);
        let now = pass_on(ctx, th, id, screen, vec![], &mut *frame);
        let Some(f) = ctx.memory(|m| m.focused()) else { continue };
        let Some(c) = now.controls.into_iter().find(|c| c.id == f.value()) else { continue };
        if order.iter().any(|o| o.id == c.id) {
            break;
        }
        order.push(c);
    }
    let same = |a: &Control, b: &Control| a.id == b.id || (a.role == b.role && a.label == b.label && a.rect.center().distance(b.rect.center()) < 2.0);
    let mut bad: Vec<String> =
        want.iter().filter(|c| !order.iter().any(|o| same(o, c))).map(|c| format!("{id:?}: Tab does not reach {:?} {:?}", c.role, c.label)).collect();
    if !bad.is_empty() {
        let went: Vec<_> = order.iter().map(|c| c.label.as_str()).collect();
        bad.push(format!("{id:?}: the way was {went:?}"));
    }
    if let Some(win) = p.inner {
        let at = |o: &Control| want.iter().find(|c| same(o, c));
        let seen: Vec<_> = order.iter().filter_map(at).collect();
        let title = |c: &Control| c.rect.center().y < win.top() + 28.0;
        for w in seen.windows(2) {
            let (a, b) = (w[0], w[1]);
            // up is right only into the next column, or out of and into the title bar
            let beside = b.rect.left() >= a.rect.right() - EPS || b.rect.right() <= a.rect.left() + EPS;
            if b.rect.bottom() <= a.rect.top() + EPS && !beside && !title(a) && !title(b) {
                bad.push(format!("{id:?}: Tab goes up from {:?} {:?} to {:?} {:?}", a.label, a.rect, b.label, b.rect));
            }
        }
    }
    WALKS.with(|w| {
        if let Some((n, all)) = w.borrow_mut().as_mut() {
            *n += 1;
            all.append(&mut bad);
        }
    });
}

/// Runs the probes of `windows` and walks each window they draw with Tab.
fn walked(windows: &[fn()]) {
    WALKS.with(|w| *w.borrow_mut() = Some((0, vec![])));
    windows.iter().for_each(|f| f());
    let (n, bad) = WALKS.with(|w| w.borrow_mut().take()).unwrap_or_default();
    assert!(n >= windows.len(), "only {n} windows of {} were walked", windows.len());
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn tab_walks_the_windows_for_sheets_layers_tags_and_the_share_picture() {
    walked(&[
        || dwg_layers(Lang::En),
        || dwg_layers_ask(Lang::En),
        || sheet_numbers(Lang::En),
        || tag_types_on(Lang::En, SCREEN),
        || share_picture(Lang::En),
        || crate::with_test_locale(Lang::Ar, || dwg_layers(Lang::Ar)),
        || crate::with_test_locale(Lang::Ar, tag_types_ar),
        || crate::with_test_locale(Lang::En, sheets_for_levels),
    ]);
}

fn sheets_for_levels() {
    let mut a = app_neutral(Lang::En);
    crate::sheet_view::add_level_sheets(&mut a.ed, false, None).unwrap();
    a.ed.try_add_level("Upper", 3.0).unwrap();
    assert!(a.run("view.sheets_for_levels"));
    probe("sheet_levels", |ctx| crate::sheet_view::windows(ctx, &mut a));
    crate::sheet_view::with(|s| *s = Default::default());
}

fn tag_types_ar() {
    use crate::modify_tools::tag_types_ui as win;
    let mut app = app_neutral(Lang::Ar);
    win::open_asking(&mut app.ed).unwrap();
    probe("tag_types", |ctx| win::show(ctx, &mut app.ed));
    win::close();
}

/// Fields first, OK and Cancel last, and the footer stands right under the last row.
#[test]
fn tab_walks_the_type_editor_and_a_window_with_a_pinned_footer() {
    walked(&[wall_type_editor_en, || help_window(Lang::En, "")]);
}

fn wall_type_editor_en() {
    use crate::shell::panels::wall_type_editor as we;
    crate::with_test_locale(Lang::En, || {
        let (cat, look) = (Catalog::new(Lang::En), Theme::new(Mode::Dark, Density::Compact));
        let mut ed = we::test_editor();
        let id = ed.walls[0].wall_type;
        let mut d = we::WallTypeDraft::load(&ed.model, id, ed.tool.units).unwrap();
        let p = probe("wall_type_editor", |c| {
            we::window(c, &look, &cat, false, &mut ed, &mut d);
        });
        let (win, ok) = (p.inner.expect("window"), button(&p, "footer", &cat.tf("type_dialog.typedial.ok_n", &[("n", &d.walls.to_string())])).rect);
        assert!(win.contains_rect(ok), "{ok:?} leaves {win:?}");
        let last = p.scrolls.iter().map(|r| r.bottom()).fold(win.top(), f32::max);
        assert!(ok.top() - last < 32.0, "an empty strip over the buttons: {last} to {ok:?}");
    });
}

#[test]
fn tab_walks_the_start_page_and_the_update_window() {
    walked(&[|| start_screen_at_desktop_widths(Lang::En), || update_news(Lang::En)]);
}

#[test]
fn tab_walks_the_loading_window_and_the_question_before_it() {
    walked(&[|| qa_load_window(Lang::En), || qa_open_card(Lang::En)]);
}

#[test]
fn tab_walks_every_settings_page() {
    walked(&[|| settings_anatomy_at_desktop_widths(Lang::En), || qa_settings_logo(Lang::En)]);
}

#[test]
fn tab_walks_the_ai_windows() {
    walked(&[
        || ai_settings_query(Lang::En),
        || ai_access(Lang::En, false),
        || ai_access(Lang::En, true),
        || ai_audit(Lang::En),
        || drop(crate::ai::ui::consent::layout_probe(Lang::En)),
        || drop(crate::ai::ui::attach_ui::layout_probe(Lang::En)),
    ]);
}

/// 1280x720 pixels at 150 % scaling.
const SMALL: (f32, f32) = (853.0, 480.0);

/// Beside it: 800x520, 1366x768, and that screen at 200 % (the text grows with the interface).
const SIZES: [(f32, f32); 4] = [SMALL, (800.0, 520.0), (1366.0, 768.0), (683.0, 384.0)];

thread_local! {
    static AT: Cell<(f32, f32)> = const { Cell::new(SMALL) };
}

/// The windows that keep typed text stand whole on a small screen and are reached with Tab alone.
#[test]
fn tab_walks_the_windows_with_typed_text_on_a_small_screen() {
    crate::with_test_locale(Lang::En, || {
        for size in SIZES {
            AT.set(size);
            walked(&[level_small, phases_small, scope_small, issues_small, coordination_small, grid_set_small, find_small]);
        }
    });
}

fn stands(tag: &str, p: &Probe) {
    assert_contract(tag, p, false);
    let (win, screen) = (p.inner.expect("window"), p.screen.expect("screen"));
    assert!(screen.expand(EPS).contains_rect(win), "{tag}: window {win:?} leaves {screen:?}");
}

fn level_small() {
    let mut a = app_neutral(Lang::En);
    a.start_level_edit(None);
    stands("level", &probe_on(dialog_id("level"), AT.get(), |c| a.layout_level(c, false)));
}

fn phases_small() {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::schedule::test_room(&mut ed);
    crate::phase_ui::open_window();
    stands("phases", &probe_on(dialog_id("phases"), AT.get(), |c| crate::phase_ui::window(c, &mut ed, false)));
}

fn scope_small() {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::schedule::test_room(&mut ed);
    crate::scope_ui::open_window();
    stands("scope", &probe_on(dialog_id("scope"), AT.get(), |c| crate::scope_ui::window(c, &mut ed, false)));
}

fn issues_small() {
    for (key, form) in [("issues.issues", false), ("ag4.issue_new", true)] {
        let mut a = app_in(Lang::En);
        // the list and the form share the state of one window
        crate::issues_ui::layout_reset();
        stands(key, &probe_on(dialog_id(key), AT.get(), |c| crate::issues_ui::layout_frame(&mut a, c, form)));
    }
}

fn coordination_small() {
    let mut a = app_in(Lang::En);
    let mut win = crate::links_ui::coord::window::Win::default();
    win.open = true;
    let p = probe_on(dialog_id("coordination"), AT.get(), |c| crate::links_ui::coord::window::frame(&mut a, &mut win, None, c));
    stands("coordination", &p);
}

fn grid_set_small() {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::grid_set_ui::open();
    stands("grid set", &probe_on(dialog_id("grid_set"), AT.get(), |c| crate::grid_set_ui::window(c, &mut ed, false)));
}

fn find_small() {
    let mut a = app_neutral(Lang::En);
    crate::find_replace::open_for_layout(true, "Office", "Lab");
    stands("find", &probe_on(dialog_id("find_replace.find"), AT.get(), |c| crate::find_replace::frame(&mut a, c)));
    crate::find_replace::open_for_layout(false, "", "");
}

#[cfg(feature = "link")]
#[test]
fn tab_walks_the_link_question() {
    walked(&[|| drop(crate::link::panel::consent_layout_probe(&mut app_neutral(Lang::En)))]);
}

/// The cross, Cancel and Esc close an unchanged wall type at once and ask about a changed one.
#[test]
fn a_changed_wall_type_is_not_left_without_an_answer() {
    use crate::shell::panels::wall_type_editor as we;
    crate::with_test_locale(Lang::En, || {
        let (cat, look) = (Catalog::new(Lang::En), Theme::new(Mode::Dark, Density::Compact));
        let ask = egui::Id::new(("ddc.modal", "wall_type_editor.ask"));
        let mut ed = we::test_editor();
        let id = ed.walls[0].wall_type;
        // what leaves it, the answer, whether the window goes, whether the layer is stored
        let cases = [("esc", "", true, false), ("esc", "type_dialog.typedial.cancel", false, false), ("cross", "type_layers.unsaved.discard", true, false), ("cross", "type_dialog.typedial.apply", true, true), ("cancel", "type_dialog.typedial.cancel", false, false), ("cancel", "", true, false)];
        for (by, answer, goes, stored) in cases {
            // counted per case: a saving case before this one left its layer stored
            let was = ed.model.wall_type_layers_full(id).unwrap().len();
            let mut d = we::WallTypeDraft::load(&ed.model, id, ed.tool.units).unwrap();
            if !answer.is_empty() {
                assert!(d.add(None));
            }
            let (ctx, mut th) = driven_ctx();
            let shown = Cell::new(true);
            let mut go = |events: Vec<egui::Event>, id: egui::Id| {
                pass_on(&ctx, &mut th, id, SCREEN, events, &mut |c| {
                    if shown.get() {
                        shown.set(we::window(c, &look, &cat, false, &mut ed, &mut d));
                    }
                })
            };
            let mut p = Probe::default();
            for _ in 0..FRAMES {
                p = go(vec![], dialog_id("wall_type_editor"));
            }
            if by == "esc" {
                go(key(egui::Key::Escape), ask);
            } else {
                let name = if by == "cancel" { cat.t("wall_type.wt.cancel").to_string() } else { "\u{2715}".into() };
                click(button(&p, by, &name).rect.center()).into_iter().for_each(|e| drop(go(e, ask)));
            }
            assert_eq!(shown.get(), !answer.is_empty(), "{by} {answer}: asks only about changes");
            if !answer.is_empty() {
                for _ in 0..FRAMES {
                    p = go(vec![], ask);
                }
                click(button(&p, by, &cat.t(answer)).rect.center()).into_iter().for_each(|e| drop(go(e, ask)));
                assert_eq!(shown.get(), !goes, "{by} {answer}");
            }
            let now = ed.model.wall_type_layers_full(id).unwrap().len();
            assert_eq!(now, was + usize::from(stored), "{by} {answer}");
        }
    });
}

/// The palette opens all three windows; the numbers window opened again keeps what was typed.
#[test]
fn the_palette_opens_numbers_layers_and_tag_types_and_keeps_typed_values() {
    use crate::modify_tools::tag_types_ui as tags;
    crate::with_test_locale(Lang::En, || {
        let mut app = app_neutral(Lang::En);
        for n in ["1", "2"] {
            app.ed.model.add_sheet(&ddc_model::SheetDef::new(n, "Plan")).unwrap();
        }
        assert!(app.run("view.sheet_numbers"));
        crate::sheet_view::with(|s| {
            let w = s.numbers.as_mut().expect("the window is open");
            (w.text, w.first) = ("X-###".into(), 7.0);
        });
        assert!(app.run("view.sheet_numbers"));
        crate::sheet_view::with(|s| {
            let w = s.numbers.take().expect("still open");
            assert_eq!((w.text.as_str(), w.first), ("X-###", 7.0));
            assert_eq!(w.plan(&app.ed, false).unwrap().len(), 2, "all sheets of the project");
        });
        assert!(app.run("view.dwg_layers"));
        assert!(crate::sheet_view::with(|s| s.layers.take()).is_some());
        assert!(app.run("ann.tag_types"));
        let p = probe("tag_types", |ctx| tags::show(ctx, &mut app.ed));
        tags::close();
        assert!(p.inner.is_some());
    });
}

/// Read from the right the parts stand on the right and name, colour, weight follow leftwards,
/// every column in one line.
#[test]
fn the_layer_table_is_mirrored_with_its_columns_in_line() {
    for lang in [Lang::En, Lang::Ar] {
        crate::with_test_locale(lang, || {
            let mut app = app_neutral(lang);
            let w = crate::sheet_view::LayersWin::new(&app.ed, false);
            crate::sheet_view::with(|s| s.layers = Some(w));
            let p = probe("dwg_layers", |ctx| crate::sheet_view::windows(ctx, &mut app));
            crate::sheet_view::with(|s| s.layers = None);
            let col = |k: &str| {
                let head = format!("{}, ", Catalog::new(lang).t(&format!("dwg_layers.col.{k}")));
                let x: Vec<f32> = p.controls.iter().filter(|c| c.label.starts_with(&head)).map(|c| c.rect.center().x).collect();
                assert!(x.len() > 2 && x.iter().all(|v| (v - x[0]).abs() < 1.0), "{lang:?} {k}: {x:?}");
                x[0]
            };
            let win = p.inner.expect("the window is open");
            // from the side reading starts at: room for the part, then name, colour, weight
            let from = |x: f32| if lang == Lang::Ar { win.right() - x } else { x - win.left() };
            let x = [col("name"), col("color"), col("weight")].map(from);
            assert!(x[0] > 160.0 && x[0] < x[1] && x[1] < x[2], "{lang:?}: {x:?}");
            let part = Catalog::new(lang).t("dwg_layers.col.part").to_string();
            let drawn = ddc_ui::rtl::display(&part).into_owned();
            let head = p.spans.iter().find(|(t, _)| *t == part || *t == drawn).unwrap_or_else(|| panic!("{lang:?}: no head {part:?}")).1;
            assert!(from(head.center().x) < x[0], "{lang:?}: the part comes first, {head:?} {x:?}");
        });
    }
}

/// However many fields a row has, its cross stands at the same place at the end of the row.
#[test]
fn the_cross_of_a_tag_row_does_not_wander() {
    use crate::modify_tools::tag_types_ui as win;
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        let mut app = app_neutral(lang);
        win::open_asking(&mut app.ed).unwrap();
        let p = crate::with_test_locale(lang, || probe("tag_types", |ctx| win::show(ctx, &mut app.ed)));
        win::close();
        let cross = Catalog::new(lang).t("annot_text.legend.remove");
        let x: Vec<f32> = p.controls.iter().filter(|c| c.label == cross).map(|c| c.rect.center().x).collect();
        assert!(x.len() > 2, "{lang:?}: {:?}", p.controls);
        assert!(x.iter().all(|v| (v - x[0]).abs() < 1.0), "{lang:?}: {x:?}");
    }
}
