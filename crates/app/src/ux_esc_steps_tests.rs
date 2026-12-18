// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! UX review items R2 (Esc), Q2 (a hint for every step of every tool) and Q1 (Move: preselection,
//! base point, typed distance and angle, joined walls follow).
use crate::editor::{Editor, Sel};
use crate::modify_tools::tests::walls;
use crate::modify_tools::{ModTool, Op, Out};
use crate::shell::EditorApp;
use crate::wall_tool::{Event, Key};
use ddc_geom::{v2, V2};
use ddc_ui::i18n::Lang;

fn near(a: V2, b: V2) -> bool {
    (a - b).len() < 1e-6
}

fn ends(ed: &Editor, id: i64) -> (V2, V2) {
    let w = ed.walls.iter().find(|w| w.id == id).expect("wall");
    (w.a, w.b)
}

fn room(ed: &mut Editor) -> Vec<i64> {
    walls(ed, &[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0)), ((4.0, 3.0), (0.0, 3.0)), ((0.0, 3.0), (0.0, 0.0))]);
    ed.walls.iter().map(|w| w.id).collect()
}

// ---- R2 ------------------------------------------------------------------------------------

/// Esc with nothing to cancel clears the selection; a tool is left first, the selection second.
#[test]
fn esc_clears_the_selection_when_idle() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = room(&mut ed);
    ed.set_mode(crate::wall_tool::Mode::Select);
    ed.selection = vec![Sel::Wall(ids[0])];
    ed.handle(Event::Key(Key::Escape));
    assert!(ed.selection.is_empty(), "Esc left the selection: {:?}", ed.selection);
}

/// The first Esc ends the running tool and keeps the selection, the second clears it.
#[test]
fn esc_layers_step_then_tool_then_selection() {
    let mut a = crate::layout_contract::app_in(Lang::En);
    let ids = room(&mut a.ed);
    a.ed.selection = vec![Sel::Wall(ids[0])];
    assert!(a.run("mod.move"));
    assert!(a.active_command().is_some(), "Move did not start");
    a.ed.handle(Event::Click(v2(1.0, 0.0))); // base point
    a.ed.handle(Event::Key(Key::Escape)); // step: the base point goes
    assert!(a.active_command().is_some());
    assert_eq!(a.ed.selection.len(), 1);
    a.ed.handle(Event::Key(Key::Escape)); // tool
    assert!(a.active_command().is_none(), "the tool is still on");
    assert_eq!(a.ed.selection.len(), 1, "the tool's Esc kept the selection");
    a.ed.handle(Event::Key(Key::Escape)); // selection
    assert!(a.ed.selection.is_empty());
}

/// Esc through the window: the contextual tab closes and the tab the user came from is back.
#[test]
fn esc_returns_to_the_previous_ribbon_tab() {
    let mut a = crate::layout_contract::app_in(Lang::En);
    let ids = room(&mut a.ed);
    let known: Vec<String> = ["arch", "struct", "view"].map(String::from).to_vec();
    a.sh.ribbon.set_tab("view", &known);
    let before = a.sh.ribbon.tab.clone();
    a.ed.selection = vec![Sel::Wall(ids[0])];
    let cat = a.selection_category();
    a.sh.ribbon.set_context(cat);
    assert_ne!(a.sh.ribbon.tab, before, "a selection opens the contextual tab");
    a.ed.handle(Event::Key(Key::Escape));
    let cat = a.selection_category();
    a.sh.ribbon.set_context(cat);
    assert_eq!(a.sh.ribbon.tab, before);
}

// ---- Q1 ------------------------------------------------------------------------------------

/// Pre-selection: no select step, the base point is the first click (guard, already worked).
#[test]
fn move_with_a_selection_skips_the_pick_and_takes_a_base_point() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = room(&mut ed);
    let mut t = ModTool::new(Op::Move, &[Sel::Wall(ids[0])]);
    assert!(!t.selecting);
    assert_eq!(t.step(), "first");
    assert_eq!(t.click(&mut ed, v2(0.0, 0.0)), Out::Nothing);
    assert_eq!(t.step(), "second");
}

/// A typed number without a base point moves the selection that far toward the cursor, the
/// joined walls follow and the contour stays closed (one undo step).
#[test]
fn move_typed_distance_without_a_base_point_moves_and_keeps_the_contour_closed() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = room(&mut ed);
    let steps = ed.undo_len();
    let mut t = ModTool::new(Op::Move, &[Sel::Wall(ids[0])]);
    t.hover(&ed, v2(2.0, -5.0)); // the direction: straight down
    "1000".chars().for_each(|c| t.char(c));
    assert_eq!(t.enter(&mut ed), Out::Exit, "the number stayed in the field");
    let (b0, b1) = ends(&ed, ids[0]);
    assert!(near(b0, v2(0.0, -1.0)) && near(b1, v2(4.0, -1.0)), "{b0:?} {b1:?}");
    assert!(near(ends(&ed, ids[3]).1, b0), "left wall follows");
    assert!(near(ends(&ed, ids[1]).0, b1), "right wall follows");
    assert_eq!(ed.undo_len(), steps + 1);
    ed.undo();
    assert!(near(ends(&ed, ids[0]).0, v2(0.0, 0.0)) && near(ends(&ed, ids[3]).0, v2(0.0, 3.0)));
}

/// With a base point the number runs along the direction to the cursor (guard).
#[test]
fn move_typed_distance_after_a_base_point() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = room(&mut ed);
    let mut t = ModTool::new(Op::Move, &[Sel::Wall(ids[0])]);
    t.click(&mut ed, v2(1.0, 0.0));
    t.hover(&ed, v2(1.0, 4.0));
    "500".chars().for_each(|c| t.char(c));
    assert_eq!(t.enter(&mut ed), Out::Exit);
    assert!(near(ends(&ed, ids[0]).0, v2(0.0, 0.5)));
}

/// `distance<angle`: the direction is typed too, whatever the cursor does.
#[test]
fn move_typed_distance_and_angle() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = room(&mut ed);
    let mut t = ModTool::new(Op::Move, &[Sel::Wall(ids[0])]);
    t.click(&mut ed, v2(1.0, 0.0));
    t.hover(&ed, v2(5.0, 0.0));
    "2000<90".chars().for_each(|c| t.char(c));
    assert_eq!(t.enter(&mut ed), Out::Exit, "{:?}", t.input);
    assert!(near(ends(&ed, ids[0]).0, v2(0.0, 2.0)), "{:?}", ends(&ed, ids[0]));
}

/// A bad number is refused with a reason and nothing moves.
#[test]
fn move_typed_garbage_is_refused_and_moves_nothing() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = room(&mut ed);
    let steps = ed.undo_len();
    let mut t = ModTool::new(Op::Move, &[Sel::Wall(ids[0])]);
    "1.2.3".chars().for_each(|c| t.char(c));
    assert!(matches!(t.enter(&mut ed), Out::Refused(_)));
    assert_eq!(ed.undo_len(), steps);
}

/// Joined walls follow a click-click move too: the contour stays closed (guard, already worked).
#[test]
fn move_by_two_clicks_keeps_the_contour_closed() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids = room(&mut ed);
    let mut t = ModTool::new(Op::Move, &[Sel::Wall(ids[0])]);
    t.click(&mut ed, v2(0.0, 0.0));
    assert_eq!(t.click(&mut ed, v2(0.0, -1.5)), Out::Exit);
    for (i, j) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
        assert!(near(ends(&ed, ids[i]).1, ends(&ed, ids[j]).0), "gap between wall {i} and {j}");
    }
}

// ---- Q2 ------------------------------------------------------------------------------------

/// Clicks that walk a tool through its steps on the test room.
const WALK: [(f64, f64); 5] = [(1.0, 0.0), (3.0, 0.0), (4.0, 1.5), (2.0, 3.0), (0.0, 1.0)];

fn walk_tool(id: &str, with_selection: bool) -> Vec<(String, String)> {
    // a tool that saves a file (str.analytical_export) must not open the OS dialog: on Windows it
    // waits for a click forever (issue #35); every picker of this thread now cancels
    crate::file_pick::script_picks(vec![]);
    let mut a = crate::layout_contract::app_in(Lang::En);
    let ids = room(&mut a.ed);
    if with_selection {
        a.ed.selection = vec![Sel::Wall(ids[0])];
    }
    let mut seen = vec![];
    let mut note = |a: &EditorApp| {
        if let Some(h) = a.step_hint() {
            if !seen.contains(&h) {
                seen.push(h);
            }
        }
    };
    if !a.run(id) || (a.active_command().is_none() && !a.ed.tool_armed() && !a.ed.opening_mode) {
        crate::file_pick::clear_script();
        return vec![];
    }
    note(&a);
    for (x, y) in WALK {
        a.ed.handle(Event::Move(v2(x, y)));
        a.ed.handle(Event::Click(v2(x, y)));
        note(&a);
    }
    crate::file_pick::clear_script();
    seen
}

/// Every interactive tool of the registry says what to do at each step, in the UI language.
/// All tools without a hint are reported at once.
#[test]
fn every_interactive_tool_has_a_hint_for_every_step() {
    let reg = ddc_ui::commands::Registry::builtin();
    let cat = ddc_ui::i18n::Catalog::new(Lang::En);
    let mut bad: Vec<String> = vec![];
    let mut tools = 0;
    for c in reg.all() {
        let id = c.id.as_str();
        if !["arch.", "str.", "mod.", "ann.", "mep."].iter().any(|p| id.starts_with(p)) || c.alias.is_some() {
            continue;
        }
        for sel in [false, true] {
            let steps = walk_tool(id, sel);
            if steps.is_empty() {
                continue;
            }
            tools += 1;
            for (t, s) in steps {
                let k = crate::shell::hint_key(&t, &s);
                if cat.t(&k) == k {
                    bad.push(format!("{id} (selection={sel}): no text for {k}"));
                }
            }
        }
    }
    assert!(tools >= 20, "the walk found only {tools} interactive tools");
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{} steps without a hint:\n{}", bad.len(), bad.join("\n"));
}

/// The card shows the step line, not only the generic keys of the scope.
#[test]
fn the_card_names_the_step_of_the_tool() {
    let mut a = crate::layout_contract::app_in(Lang::En);
    let ids = room(&mut a.ed);
    a.ed.selection = vec![Sel::Wall(ids[0])];
    assert!(a.run("mod.rotate"));
    let first = a.step_hint_text().expect("rotate has a first-step line");
    a.ed.handle(Event::Click(v2(0.0, 0.0)));
    a.ed.handle(Event::Click(v2(1.0, 0.0)));
    let second = a.step_hint_text().expect("rotate has a second-step line");
    assert_ne!(first, second, "the line does not follow the step");
    assert_eq!(crate::ix_card::step_line(&a), Some(second));
}

/// Rotate, Array, Split, Slab, Roof and Section: every step has its own line, in the languages
/// of the screenshots, and the walk of the tool shows it in the status bar.
#[test]
fn modify_roof_slab_and_section_name_every_step() {
    let cats: Vec<_> = [Lang::En, Lang::De, Lang::Es, Lang::Ar].map(ddc_ui::i18n::Catalog::new).into();
    let has = |t: &str, s: &str| {
        let k = crate::shell::hint_key(t, s);
        cats.iter().all(|c| c.t(&k) != k)
    };
    let mut bad: Vec<String> = vec![];
    for (id, want) in [("mod.rotate", vec!["first", "second"]), ("mod.array", vec!["first", "second"])] {
        let seen = walk_tool(id, true);
        for w in want {
            if !seen.iter().any(|(_, s)| s == w) {
                bad.push(format!("{id}: the walk never showed step {w}: {seen:?}"));
            }
        }
        for (t, s) in &seen {
            if !has(t, s) {
                bad.push(format!("{id}: no text in every language for {t}.{s}"));
            }
        }
    }
    for (t, s) in [
        ("split", "pick"), ("split", "parts"), ("split", "slab"), ("array", "center"), ("rotate", "select"),
        ("roof", "pick"), ("roof", "walls"), ("roof", "first"), ("roof", "next"),
        ("struct_slab", "pick"), ("struct_slab", "walls"), ("struct_slab", "first"), ("struct_slab", "next"),
        ("section", "first"), ("section", "next"),
    ] {
        if !has(t, s) {
            bad.push(format!("no text in every language for {t}.{s}"));
        }
    }
    let mut a = crate::layout_contract::app_in(Lang::En);
    assert!(a.run("view.section"));
    assert_eq!(a.step_hint(), Some(("section".into(), "first".into())));
    assert!(a.step_hint_text().is_some());
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
