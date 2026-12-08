// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The AI workspace on the whole app: first in the title bar, its panels and tool column in
//! place of the ribbon, the layout it replaced given back exactly, room for the model at
//! 1280x720 and 1920x1080, every command named and documented, the model untouched.
use super::*;
use crate::ai::ui::tests_modes::Shell;
use crate::layout_contract::Probe;
use ddc_ui::help::Library;
use ddc_ui::workspace::Surface;
use ddc_ui::Lang;

const SIZES: [(f32, f32); 2] = [(1280.0, 720.0), (1920.0, 1080.0)];
const EPS: f32 = 0.5;

fn tool_ids() -> Vec<&'static str> {
    TOOLS.iter().flat_map(|g| g.iter().copied()).collect()
}

/// Commands a person reaches in the workspace: the column, the way in and out, the strip fold.
fn commands() -> Vec<&'static str> {
    let mut v = tool_ids();
    v.extend([CMD, "ui.panel.fold.ai_results"]);
    v
}

/// Name a button of the column carries (its tip title).
fn tool_name(a: &EditorApp, id: &str) -> String {
    match id {
        "edit.undo" => a.undo_redo_name(true),
        "edit.redo" => a.undo_redo_name(false),
        _ => a.label(id),
    }
}

/// Labelled controls of the left column, top to bottom.
fn column(p: &Probe) -> Vec<String> {
    // above the status bar, whose first items sit at the left edge too
    let bottom = p.screen.map_or(f32::INFINITY, |s| s.bottom() - 48.0);
    let left = |c: &&crate::layout_contract::Control| c.rect.right() <= 64.0 && c.rect.bottom() < bottom;
    let mut c: Vec<_> = p.controls.iter().filter(left).filter(|c| !c.label.is_empty()).collect();
    c.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    c.iter().map(|c| c.label.clone()).collect()
}

/// Ribbon tab names drawn left of the assistant (the chat has tabs of its own).
fn ribbon_tabs(a: &EditorApp, p: &Probe, size: (f32, f32)) -> Vec<String> {
    let names: Vec<String> = a.sh.reg.tabs().iter().map(|t| a.sh.cat.t(&format!("tab.{t}"))).collect();
    let right = size.0 - fit(egui::vec2(size.0, size.1)).chat_w;
    p.controls
        .iter()
        .filter(|c| c.rect.right() < right && names.contains(&c.label))
        .map(|c| c.label.clone())
        .collect()
}

/// Title-bar segments of the work-mode group, left to right.
fn segments(a: &EditorApp, p: &Probe) -> Vec<String> {
    let titles: Vec<String> = ["ai", "plan", "3d", "split"]
        .iter()
        .map(|k| a.sh.cat.t(&format!("workspace.view.{k}.tip")))
        .collect();
    let mut s: Vec<_> = p.controls.iter().filter(|c| c.rect.top() < 48.0 && titles.contains(&c.label)).collect();
    s.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
    s.iter().map(|c| c.label.clone()).collect()
}

fn overlaps(p: &Probe) -> Vec<String> {
    let b: Vec<_> = p
        .controls
        .iter()
        .filter(|c| c.role == egui::accesskit::Role::Button && c.rect.is_positive() && !c.clipped_out)
        .collect();
    let mut bad = vec![];
    for (i, x) in b.iter().enumerate() {
        for y in &b[i + 1..] {
            let s = x.rect.intersect(y.rect);
            let nested = x.rect.expand(EPS).contains_rect(y.rect) || y.rect.expand(EPS).contains_rect(x.rect);
            if s.width() > 1.0 && s.height() > 1.0 && !nested {
                bad.push(format!("{:?} {:?} x {:?} {:?}", x.label, x.rect, y.label, y.rect));
            }
        }
    }
    bad
}

/// Every control on screen, no control text cut, no buttons over each other.
fn faults(p: &Probe, size: (f32, f32)) -> Vec<String> {
    let sr = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size.0, size.1));
    let mut bad = vec![];
    for c in &p.controls {
        if !c.clipped_out && !sr.expand(EPS).contains_rect(c.rect) {
            bad.push(format!("{:?} {:?} {:?} leaves the window", c.role, c.label, c.rect));
        }
    }
    for e in &p.elided {
        if p.controls.iter().any(|c| c.label.trim() == e.trim()) {
            bad.push(format!("control text {e:?} is cut"));
        }
    }
    bad.extend(overlaps(p));
    bad
}

fn model_area(p: &Probe) -> f32 {
    p.canvas.iter().map(|r| r.area()).fold(0.0, f32::max)
}

/// A layout far from the workspace's: wide browser and inspector, chat closed and folded,
/// the assistant as a floating card, the "context" layout.
fn customised(s: &mut Shell) {
    s.app.set_layout("context");
    s.settle();
    let p = &mut s.app.prefs;
    p.browser_open = true;
    p.browser_width = 300.0;
    p.props_open = true;
    p.props_width = 350.0;
    p.ai_panel_open = false;
    p.ai_panel_w = 333.0;
    panel_fold_set(p, "ai_chat", true);
    crate::ai::ui::card_set("card");
    s.settle();
}

fn panel_fold_set(p: &mut crate::prefs::Prefs, id: &str, on: bool) {
    set_listed(&mut p.panels_collapsed, id, on);
}

#[test]
fn fit_and_back_survive_a_round_trip() {
    for (w, h) in SIZES {
        let f = fit(egui::vec2(w, h));
        assert!((CHAT_W.0..=CHAT_W.1).contains(&f.chat_w), "{w}: {f:?}");
        assert!((RESULTS_H.0..=RESULTS_H.1).contains(&f.results_h), "{h}: {f:?}");
        // both common sizes start with the strip folded: the model keeps its height
        assert!(!f.results_open, "{h}");
    }
    assert!(fit(egui::vec2(2560.0, 1440.0)).results_open);
    let b = Back {
        prev: "focus".into(),
        layout: Layout { browser_width: 301.0, ai_panel_open: false, ..Layout::capture(&Default::default()) },
        chat_folded: true,
        card: "collapsed".into(),
    };
    assert_eq!(Back::from_json(&b.to_json()), Some(b.clone()));
    // a stash naming the workspace itself leads back to the first preset
    let mut v = b.to_json();
    v["prev"] = "ai".into();
    assert_eq!(Back::from_json(&v).unwrap().prev, PRESET_IDS[0]);
}

#[test]
fn ai_is_the_first_segment_of_the_title_bar() {
    let mut s = Shell::new(Lang::En, (1920.0, 1080.0));
    let p = s.settle();
    let seg = segments(&s.app, &p);
    assert_eq!(seg.len(), 4, "{seg:?}");
    assert_eq!(seg[0], s.app.sh.cat.t("workspace.view.ai.tip"), "{seg:?}");
    let at = p.controls.iter().find(|c| c.label == seg[0]).unwrap().rect.center();
    s.click(at);
    assert!(s.app.in_ai_workspace(), "the first segment enters the workspace");
    // one click on a view segment leaves it for that view
    let p = s.settle();
    let at = p.controls.iter().find(|c| c.label == seg[1]).unwrap().rect.center();
    s.click(at);
    assert!(!s.app.in_ai_workspace(), "the plan segment leaves it");
}

#[test]
fn entering_shows_the_assistant_and_the_tool_column_instead_of_the_ribbon() {
    let mut bad = vec![];
    for size in SIZES {
        let mut s = Shell::new(Lang::En, size);
        let before = s.settle();
        if ribbon_tabs(&s.app, &before, size).len() < 3 {
            bad.push(format!("{size:?}: no ribbon to start with"));
        }
        assert!(s.app.run(CMD));
        let p = s.settle();
        let a = &s.app;
        if a.layout != AI_ID || a.workspace().surface != Surface::Toolbar {
            bad.push(format!("{size:?}: layout {}", a.layout));
        }
        if !crate::ai::ui::panel_shown() || crate::ai::ui::card_key() != "pinned" {
            bad.push(format!("{size:?}: assistant not docked ({})", crate::ai::ui::card_key()));
        }
        let want = fit(egui::vec2(size.0, size.1)).chat_w;
        if (a.prefs.ai_panel_w - want).abs() > 1.0 || a.prefs.props_open {
            bad.push(format!("{size:?}: chat {} inspector {}", a.prefs.ai_panel_w, a.prefs.props_open));
        }
        let tabs = ribbon_tabs(a, &p, size);
        if !tabs.is_empty() {
            bad.push(format!("{size:?}: ribbon still drawn {tabs:?}"));
        }
        let col = column(&p);
        let mut want: Vec<String> = vec![a.sh.cat.t("opt.select_tip")];
        want.extend(tool_ids().iter().map(|id| tool_name(a, id)));
        want.push(a.sh.cat.t("ai_ws.back.ribbon"));
        let want: Vec<String> = want.iter().map(|t| ddc_ui::widgets::split_tip(t).0.to_string()).collect();
        if col != want {
            bad.push(format!("{size:?}: column {col:?}\n want {want:?}"));
        }
        bad.extend(faults(&p, size).into_iter().map(|f| format!("{size:?}: {f}")));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_model_gets_most_of_the_window() {
    let mut bad = vec![];
    for size in SIZES {
        let mut s = Shell::new(Lang::En, size);
        let classic = model_area(&s.settle());
        s.app.run(CMD);
        let p = s.settle();
        let ai = model_area(&p);
        let screen = size.0 * size.1;
        // the chat takes the right side; the ribbon, the inspector and the strip give it back
        if ai < classic || ai < 0.45 * screen {
            bad.push(format!("{size:?}: model {ai:.0} classic {classic:.0} screen {screen:.0}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn leaving_gives_back_the_layout_it_replaced_exactly() {
    for size in SIZES {
        let mut s = Shell::new(Lang::En, size);
        customised(&mut s);
        let was = Layout::capture(&s.app.prefs);
        let folds = s.app.prefs.panels_collapsed.clone();
        assert!(s.app.run(CMD));
        s.settle();
        assert!(s.app.in_ai_workspace());
        assert_ne!(Layout::capture(&s.app.prefs), was, "{size:?}: entering changed nothing");
        assert!(s.app.run(CMD));
        let p = s.settle();
        assert_eq!(s.app.layout, "context", "{size:?}");
        assert_eq!(Layout::capture(&s.app.prefs), was, "{size:?}");
        assert_eq!(s.app.prefs.panels_collapsed, folds, "{size:?}");
        assert_eq!(crate::ai::ui::card_key(), "card", "{size:?}");
        assert!(s.app.prefs.mode_layouts.ai_back.is_none());
        assert!(!column(&p).contains(&s.app.sh.cat.t("ai_ws.back.ribbon")), "{size:?}: column left behind");
    }
}

#[test]
fn another_layout_or_a_restart_leaves_the_workspace_too() {
    let mut s = Shell::new(Lang::En, (1280.0, 720.0));
    customised(&mut s);
    let was = Layout::capture(&s.app.prefs);
    s.app.run(CMD);
    s.settle();
    // a layout key while inside: the panels come back before the new layout applies its own
    s.app.set_layout("focus");
    s.settle();
    assert!(s.app.prefs.mode_layouts.ai_back.is_none());
    assert_eq!(crate::ai::ui::card_key(), "card");
    // a restart into another layout with the stash still saved
    s.app.prefs.mode_layouts.ai_back = Some(Back { prev: "context".into(), layout: was.clone(), chat_folded: true, card: "card".into() });
    s.app.set_layout("context");
    s.settle();
    assert!(s.app.prefs.mode_layouts.ai_back.is_none());
    assert_eq!(Layout::capture(&s.app.prefs), was);
    // the stash survives prefs.txt
    let b = Back { prev: "split".into(), layout: was, chat_folded: false, card: "collapsed".into() };
    let mut st = super::super::mode_layout::Store::default();
    st.ai_back = Some(b.clone());
    let mut back = super::super::mode_layout::Store::default();
    for line in st.text().lines() {
        let (k, v) = line.split_once('=').unwrap();
        assert!(back.read(k, v), "{k}");
    }
    assert_eq!(back.ai_back, Some(b));
}

#[test]
fn every_command_of_the_workspace_is_named_and_documented() {
    let mut bad = vec![];
    let cat = ddc_ui::Catalog::new(Lang::En);
    let keys = [
        "cmd.ui.layout.ai",
        "cmd.ui.panel.fold.ai_results",
        "workspace.name.ai",
        "workspace.purpose.ai",
        "workspace.view.ai",
        "workspace.view.ai.tip",
        "workspace.view.ai.desc",
        "ai_ws.results",
        "ai_ws.back.ribbon",
        "ai_ws.back.layout",
        "ai_ws.why.select",
        "ai_ws.why.history",
    ];
    for &l in Lang::listed() {
        let t = cat.table(l);
        for k in keys {
            if !t.contains_key(k) {
                bad.push(format!("{}: {k} missing", l.code()));
            }
        }
    }
    let s = Shell::new(Lang::En, (1280.0, 720.0));
    for lang in [Lang::En, Lang::Ru] {
        let lib = Library::builtin(lang);
        let cat = ddc_ui::Catalog::new(lang);
        for id in commands() {
            let Some(c) = s.app.sh.reg.get(id) else {
                bad.push(format!("{id}: not in the registry"));
                continue;
            };
            let name = cat.t(&c.label_key());
            if name.is_empty() || name == c.label_key() {
                bad.push(format!("{lang:?} {id}: no label"));
            }
            if lib.for_context(id).is_none() && lib.mentioning(id).is_empty() {
                bad.push(format!("{lang:?} {id}: no help topic"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Entering and leaving write nothing to the model, and the workspace code has no call that
/// could: it reads the editor only for the column's states, and sets the active tool.
#[test]
fn the_workspace_never_writes_the_model() {
    let mut s = Shell::new(Lang::En, (1280.0, 720.0));
    let (undo, redo) = (s.app.ed.undo_len(), s.app.ed.can_redo());
    for _ in 0..2 {
        s.app.run(CMD);
        s.settle();
        s.app.run(CMD);
        s.settle();
    }
    assert_eq!((s.app.ed.undo_len(), s.app.ed.can_redo()), (undo, redo));
    let src = include_str!("ai_ws.rs");
    let reads = ["tool_armed", "opening_mode", "selection", "can_undo", "can_redo", "set_mode"];
    let mut bad = vec![];
    for (i, part) in src.split("self.ed.").enumerate().skip(1) {
        let name: String = part.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if !reads.contains(&name.as_str()) {
            bad.push(format!("self.ed.{name} (use {i})"));
        }
    }
    for w in ["exec(", "commit(", "apply_plan", "transact", "ed_mut"] {
        if src.contains(w) {
            bad.push(w.to_string());
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// `cargo test -p ddc-app shots_ai_workspace -- --ignored`; `DDC_SHOT_DIR` names the folder.
#[test]
#[ignore = "needs a graphics adapter; writes screenshots to DDC_SHOT_DIR"]
fn shots_ai_workspace() {
    let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
        .expect("graphics adapter");
    let rs = crate::shot::render_state(pick).unwrap();
    let dir = std::env::var("DDC_SHOT_DIR").unwrap_or_else(|_| "C:/tmp/ai_mode_shots".into());
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for lang in [Lang::En, Lang::De] {
        for (w, h) in [(1280u32, 720u32), (1920, 1080)] {
            let mut ed = crate::query::demo_scene();
            ed.status = None;
            let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
            app.sh.cat = ddc_ui::Catalog::new(lang);
            app.set_layout(AI_ID);
            let ctx = egui::Context::default();
            let ui = |c: &egui::Context, _| app.ui(c, Some(&rs));
            let px = crate::shot::frame_ev(&rs, &ctx, (w, h), 1.0, 10, |_, _| vec![], ui);
            let name = format!("ai_ws_{}_{w}x{h}.png", lang.code());
            crate::shot::save_png(&dir.join(name), (w, h), &px).unwrap();
        }
    }
}

/// The way-back hint shows over the model, top centre, clear of the chat; no toast in the
/// chat's corner; gone once its time is up.
#[test]
fn the_way_back_hint_sits_over_the_model_and_hides() {
    let mut bad = vec![];
    for size in SIZES {
        let mut s = Shell::new(Lang::En, size);
        s.settle();
        s.app.run(CMD);
        let p = s.settle();
        let a = &s.app;
        let back = super::super::chrome::LAYOUT_BACK;
        if a.sh.toasts.live.iter().any(|t| t.command.as_deref() == Some(back)) {
            bad.push(format!("{size:?}: the layout toast is up in the chat's corner"));
        }
        let name = a.layout_name(&a.workspace());
        let model = a.chrome.fold.canvas.expect("model drawn");
        let chat_left = size.0 - fit(egui::vec2(size.0, size.1)).chat_w;
        match p.spans.iter().find(|(t, _)| t.contains(&name)) {
            None => bad.push(format!("{size:?}: no hint naming {name:?}")),
            Some((_, r)) => {
                if (r.center().x - model.center().x).abs() > model.width() / 4.0 || r.top() > model.top() + 64.0 {
                    bad.push(format!("{size:?}: hint {r:?} not at the top centre of {model:?}"));
                }
                if r.right() > chat_left || !model.contains_rect(*r) {
                    bad.push(format!("{size:?}: hint {r:?} leaves the model {model:?}"));
                }
            }
        }
        // its time is up
        s.app.chrome.ai_hint = Some(0.0);
        let p = s.settle();
        if s.app.chrome.ai_hint.is_some() || p.spans.iter().any(|(t, _)| t.contains(&name)) {
            bad.push(format!("{size:?}: hint still shown after {HINT_S} s"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The checks have the strip under the model: the chat offers no Checks tab there, and gets it
/// back on leaving.
#[test]
fn the_chat_drops_its_checks_tab_in_the_workspace() {
    let mut s = Shell::new(Lang::En, (1920.0, 1080.0));
    crate::ai::ui::tests_modes::connect();
    s.settle();
    let (checks, dialog) = (s.app.sh.cat.t("ai.tab.checks"), s.app.sh.cat.t("ai.tab.dialog"));
    let named = |p: &Probe, l: &str| p.spans.iter().any(|(t, r)| t == l && r.left() > 1920.0 - 520.0);
    s.app.run(CMD);
    let p = s.settle();
    assert!(named(&p, &dialog), "the chat has its tabs");
    assert!(!named(&p, &checks), "Checks tab twice");
    s.app.run(CMD);
    crate::ai::ui::ws_leave(&mut s.app, "pinned", true);
    let p = s.settle();
    assert!(named(&p, &checks), "Checks tab back outside the workspace");
}
