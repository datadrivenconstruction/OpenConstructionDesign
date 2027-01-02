// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every panel of the registry can be collapsed and expanded: a control with an accessible name and
//! a tooltip in the UI language, a command for the palette and the assistant, a state that
//! survives a restart; a tool window folds to its header. Offenders are collected and reported
//! together.
use crate::layout_contract::{app_in, driven_ctx, pass_on, Probe};
use crate::shell::panel_fold::{self, Place, PANELS};
use crate::shell::EditorApp;
use crate::ui_kit::dialog::{Dialog, DialogSize};
use ddc_ui::i18n::Catalog;
use ddc_ui::Lang;
use egui::accesskit::Role;

const LANGS: [Lang; 3] = [Lang::En, Lang::De, Lang::Ar];
const SAMPLE: &str = "Sample window";

/// Every panel has a collapse and an expand control, named and explained in each language,
/// and a command that the palette and the assistant run.
#[test]
fn every_panel_has_a_collapse_control_with_a_name_and_a_tooltip() {
    let mut bad: Vec<String> = vec![];
    let en = Catalog::new(Lang::En);
    for lang in LANGS {
        let a = app_in(lang);
        let cat = &a.sh.cat;
        let mut names: Vec<(String, &str)> = vec![];
        for d in PANELS {
            let title = (d.place == Place::Window).then_some(SAMPLE);
            for now in [false, true] {
                let at = format!("{lang:?} {} {}", d.id, if now { "expand" } else { "collapse" });
                let Some(t) = panel_fold::text(cat, d, now, title) else {
                    bad.push(format!("{at}: no control"));
                    continue;
                };
                if t.name.trim().is_empty() || t.tip.trim().is_empty() {
                    bad.push(format!("{at}: empty name or tooltip"));
                }
                if t.name.contains('{') || t.name.contains("panel_fold.") || t.name == d.name_key {
                    bad.push(format!("{at}: text not filled in: {:?}", t.name));
                }
                if lang != Lang::En {
                    if let Some(e) = panel_fold::text(&en, d, now, title) {
                        if e.name == t.name {
                            bad.push(format!("{at}: not translated: {:?}", t.name));
                        }
                    }
                }
                if !now {
                    names.push((t.name, d.id));
                }
            }
            if !d.cmd.is_empty() {
                if !a.handlers.contains_key(d.cmd) {
                    bad.push(format!("{lang:?} {}: command {} has no handler", d.id, d.cmd));
                }
                if a.sh.reg.get(d.cmd).is_none() {
                    bad.push(format!("{lang:?} {}: command {} is not in the registry", d.id, d.cmd));
                }
                let key = format!("cmd.{}", d.cmd);
                let label = cat.t(&key);
                if label == key || (lang != Lang::En && label == en.t(&key)) {
                    bad.push(format!("{lang:?} {}: command {} has no label in this language", d.id, d.cmd));
                }
            } else if d.place != Place::Window {
                bad.push(format!("{lang:?} {}: no command", d.id));
            }
        }
        for (i, (n, id)) in names.iter().enumerate() {
            if let Some((_, other)) = names[i + 1..].iter().find(|(m, _)| m == n) {
                bad.push(format!("{lang:?}: {id} and {other} have the same control name {n:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}

/// Each command flips its panel and, run again, brings the state back; the choice is written
/// to the prefs and read back.
#[test]
fn the_command_of_every_panel_collapses_and_expands_it() {
    let mut bad: Vec<String> = vec![];
    for d in PANELS.iter().filter(|d| !d.cmd.is_empty()) {
        let mut a = app_in(Lang::En);
        a.prefs.browser_open = true;
        a.prefs.props_open = true;
        // these fold on screen only; the command opens them otherwise
        match d.id {
            "table" | "help" => assert!(a.run(d.cmd)),
            "ai_chat" => {
                assert!(a.run(d.cmd));
                crate::ai::ui::set_chat_dock(crate::ai::ui::ChatDock::Right);
            }
            _ => {}
        }
        let before = panel_fold::collapsed(&a.prefs, d.id);
        assert!(!before, "{}: opened by its command, yet collapsed", d.id);
        if !a.run(d.cmd) || panel_fold::collapsed(&a.prefs, d.id) == before {
            bad.push(format!("{}: {} did not change the state", d.id, d.cmd));
            continue;
        }
        let back = crate::prefs::Prefs::parse(&a.prefs.text());
        if panel_fold::collapsed(&back, d.id) != panel_fold::collapsed(&a.prefs, d.id) {
            bad.push(format!("{}: the state is not kept in the saved prefs", d.id));
        }
        // the ribbon has three states; the others return at once
        let mut runs = 1;
        while panel_fold::collapsed(&a.prefs, d.id) != before && runs < 3 {
            a.run(d.cmd);
            runs += 1;
        }
        if panel_fold::collapsed(&a.prefs, d.id) != before {
            bad.push(format!("{}: {} does not come back", d.id, d.cmd));
        }
    }
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}

fn has_button(p: &Probe, label: &str) -> bool {
    p.controls.iter().any(|c| c.role == Role::Button && c.label == label)
}

fn settle(a: &mut EditorApp, ctx: &egui::Context, th: &mut ddc_ui::Theme) -> Probe {
    let id = egui::Id::new("ddc.panel_fold.probe");
    let mut p = Probe::default();
    for _ in 0..16 {
        p = pass_on(ctx, th, id, (1440.0, 900.0), vec![], &mut |c| a.ui(c, None));
    }
    p
}

/// The docked panels draw their chevron under the name the registry gives it, and once
/// collapsed they leave a strip that opens them again.
#[test]
fn drawn_panels_show_their_chevron_and_leave_a_strip() {
    let mut bad: Vec<String> = vec![];
    for lang in LANGS {
        for id in ["ribbon", "options", "status", "browser", "props", "table", "help"] {
            let d = panel_fold::def(id).unwrap();
            crate::set_ui_lang(lang);
            let mut a = app_in(lang);
            a.prefs.browser_open = true;
            // the person's own layout: the narrow window's default strip has its own test
            a.prefs.browser_own = true;
            a.prefs.props_open = true;
            a.prefs.help_open = true;
            a.prefs.help_float = false;
            if id == "table" {
                a.set_layout("data");
            }
            let (ctx, mut th) = driven_ctx();
            let open = settle(&mut a, &ctx, &mut th);
            // the schedule's own bar has no catalog: it names the chevron by the shared lookup
            let chev = if id == "table" {
                panel_fold::text_with(&|k, x| crate::tr(k, x), d, false, None).unwrap().name
            } else {
                panel_fold::text(&a.sh.cat, d, false, None).unwrap().name
            };
            if !has_button(&open, &chev) {
                bad.push(format!("{lang:?} {id}: no button {chev:?} while open"));
            }
            panel_fold::toggle(&mut a, id);
            let shut = settle(&mut a, &ctx, &mut th);
            let strip = panel_fold::text(&a.sh.cat, d, true, None).unwrap().name;
            // the docks that had a rail before are named by their title
            let own = a.sh.cat.t(d.name_key);
            if !has_button(&shut, &strip) && !has_button(&shut, &own) {
                bad.push(format!("{lang:?} {id}: no strip {strip:?} once collapsed"));
            }
            if has_button(&shut, &chev) {
                bad.push(format!("{lang:?} {id}: the chevron is still drawn once collapsed"));
            }
        }
    }
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}

fn click(at: egui::Pos2) -> Vec<egui::Event> {
    let ev = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(at), ev(true), ev(false)]
}

/// A tool window folds to its header by the chevron and by a double-click on the header, and
/// opens again by the same; the body is not drawn while it is folded.
#[test]
fn a_tool_window_folds_to_its_header() {
    crate::set_ui_lang(Lang::En);
    let (ctx, mut th) = driven_ctx();
    let id = egui::Id::new("ddc.panel_fold.window");
    let mut open = true;
    let mut frame = |events: Vec<egui::Event>, th: &mut ddc_ui::Theme| {
        pass_on(&ctx, th, id, (1280.0, 800.0), events, &mut |c| {
            Dialog::new("t.panel_fold", SAMPLE, DialogSize::Tool).open(&mut open).show(c, |ui| {
                ui.label("body text of the window");
            });
        })
    };
    let mut p = frame(vec![], &mut th);
    for _ in 0..3 {
        p = frame(vec![], &mut th);
    }
    let collapse = format!("Collapse {SAMPLE}");
    let expand = format!("Expand {SAMPLE}");
    assert!(has_button(&p, &collapse), "no chevron named {collapse:?}");
    assert!(p.text.iter().any(|t| t.contains("body text")), "the body is not drawn");
    let at = p.controls.iter().find(|c| c.label == collapse).unwrap().rect.center();
    frame(click(at), &mut th);
    for _ in 0..3 {
        p = frame(vec![], &mut th);
    }
    assert!(has_button(&p, &expand), "no button {expand:?} once folded");
    assert!(!p.text.iter().any(|t| t.contains("body text")), "the body is drawn while folded");
    let at = p.controls.iter().find(|c| c.label == expand).unwrap().rect.center();
    frame(click(at), &mut th);
    for _ in 0..3 {
        p = frame(vec![], &mut th);
    }
    assert!(p.text.iter().any(|t| t.contains("body text")), "the body does not come back");
}

fn key_down(k: egui::Key) -> Vec<egui::Event> {
    let ev = |pressed| egui::Event::Key {
        key: k,
        physical_key: Some(k),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    vec![ev(true), ev(false)]
}

/// One key, then a few frames so that the panel has moved.
fn press(a: &mut EditorApp, ctx: &egui::Context, th: &mut ddc_ui::Theme, k: egui::Key) -> Probe {
    let id = egui::Id::new("ddc.panel_fold.keys");
    let mut p = pass_on(ctx, th, id, (1440.0, 900.0), key_down(k), &mut |c| a.ui(c, None));
    for _ in 0..4 {
        p = pass_on(ctx, th, id, (1440.0, 900.0), vec![], &mut |c| a.ui(c, None));
    }
    p
}

/// Tab until the focused control is one of `names`; the probe of that frame.
fn tab_to(a: &mut EditorApp, ctx: &egui::Context, th: &mut ddc_ui::Theme, names: &[&str]) -> bool {
    for _ in 0..120 {
        let p = press(a, ctx, th, egui::Key::Tab);
        let Some(f) = ctx.memory(|m| m.focused()) else { continue };
        if p.controls.iter().any(|c| c.id == f.value() && names.contains(&c.label.as_str())) {
            return true;
        }
    }
    false
}

/// Name of the control that has the focus.
fn focused(ctx: &egui::Context, p: &Probe) -> Option<String> {
    let f = ctx.memory(|m| m.focused())?;
    p.controls.iter().find(|c| c.id == f.value()).map(|c| c.label.clone())
}

/// The keyboard reaches the chevron of a panel and Enter or Space folds it; the strip it
/// leaves takes the focus and opens it again by the same keys.
#[test]
fn the_keyboard_folds_and_unfolds_a_panel() {
    let mut bad: Vec<String> = vec![];
    for (id, key) in [
        ("browser", egui::Key::Enter),
        ("props", egui::Key::Space),
        ("options", egui::Key::Enter),
        ("status", egui::Key::Space),
    ] {
        crate::set_ui_lang(Lang::En);
        let mut a = app_in(Lang::En);
        a.prefs.browser_open = true;
        // only the browser case needs it docked: its rows would lengthen the Tab round of the others
        a.prefs.browser_own = id == "browser";
        a.prefs.props_open = true;
        let d = panel_fold::def(id).unwrap();
        let (ctx, mut th) = driven_ctx();
        settle(&mut a, &ctx, &mut th);
        let chev = panel_fold::text(&a.sh.cat, d, false, None).unwrap().name;
        if !tab_to(&mut a, &ctx, &mut th, &[chev.as_str()]) {
            bad.push(format!("{id}: Tab never reaches {chev:?}"));
            continue;
        }
        press(&mut a, &ctx, &mut th, key);
        if !panel_fold::collapsed(&a.prefs, id) {
            bad.push(format!("{id}: {key:?} on {chev:?} did not collapse it"));
            continue;
        }
        let strip = panel_fold::text(&a.sh.cat, d, true, None).unwrap().name;
        let own = a.sh.cat.t(d.name_key);
        let now = focused(&ctx, &settle(&mut a, &ctx, &mut th));
        if now.as_ref() != Some(&strip) && now.as_ref() != Some(&own) {
            bad.push(format!("{id}: the focus is on {now:?}, not on the strip {strip:?}"));
            continue;
        }
        press(&mut a, &ctx, &mut th, key);
        if panel_fold::collapsed(&a.prefs, id) {
            bad.push(format!("{id}: {key:?} on the strip did not open it"));
            continue;
        }
        let now = focused(&ctx, &settle(&mut a, &ctx, &mut th));
        if now.as_ref() != Some(&chev) {
            bad.push(format!("{id}: opened, the focus is on {now:?}, not on {chev:?}"));
        }
    }
    assert!(bad.is_empty(), "{} problems:
{}", bad.len(), bad.join("
"));
}

/// A key held on the chevron folds the panel and leaves it folded, though the strip has the focus
/// by then; held again there, it opens it.
#[test]
fn a_held_key_folds_a_panel_once() {
    let mut bad: Vec<String> = vec![];
    for (id, key) in [("props", egui::Key::Enter), ("options", egui::Key::Space)] {
        crate::set_ui_lang(Lang::En);
        let mut a = app_in(Lang::En);
        a.prefs.browser_open = true;
        a.prefs.props_open = true;
        let (ctx, mut th) = driven_ctx();
        settle(&mut a, &ctx, &mut th);
        let chev = panel_fold::text(&a.sh.cat, panel_fold::def(id).unwrap(), false, None).unwrap().name;
        assert!(tab_to(&mut a, &ctx, &mut th, &[chev.as_str()]), "{id}: Tab never reaches {chev:?}");
        let (down, up) = (key_down(key).remove(0), key_down(key).remove(1));
        let win = egui::Id::new("ddc.panel_fold.keys");
        for want in [true, false] {
            for n in 0..8 {
                pass_on(&ctx, &mut th, win, (1440.0, 900.0), vec![down.clone()], &mut |c| a.ui(c, None));
                if panel_fold::collapsed(&a.prefs, id) != want {
                    bad.push(format!("{id}: {key:?} held, press {n}: folded is not {want}"));
                }
            }
            pass_on(&ctx, &mut th, win, (1440.0, 900.0), vec![up.clone()], &mut |c| a.ui(c, None));
            settle(&mut a, &ctx, &mut th);
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The assistant as a floating card folds to its button by the same command, and back.
#[test]
fn the_floating_assistant_folds_by_the_registry_command() {
    crate::set_ui_lang(Lang::En);
    let mut a = app_in(Lang::En);
    let (ctx, mut th) = driven_ctx();
    assert!(a.run("ai.ask"));
    settle(&mut a, &ctx, &mut th);
    assert_eq!(crate::ai::ui::card_folded(), Some(false), "the assistant is not a card on screen");
    assert!(a.run("ui.panel.fold.ai_chat"));
    settle(&mut a, &ctx, &mut th);
    assert_eq!(crate::ai::ui::card_folded(), Some(true), "the command did not fold the card");
    assert!(!panel_fold::collapsed(&a.prefs, "ai_chat"), "the card is folded by its own state");
    assert!(a.run("ui.panel.fold.ai_chat"));
    settle(&mut a, &ctx, &mut th);
    assert_eq!(crate::ai::ui::card_folded(), Some(false), "the command did not open the card");
}

/// A window that was folded and opened again has the size it had.
#[test]
fn a_tool_window_keeps_its_size_through_a_fold() {
    crate::set_ui_lang(Lang::En);
    let (ctx, mut th) = driven_ctx();
    let id = egui::Id::new(("ddc.dialog", "t.panel_fold_size"));
    let mut open = true;
    let mut frame = |events: Vec<egui::Event>, th: &mut ddc_ui::Theme| {
        pass_on(&ctx, th, id, (1280.0, 800.0), events, &mut |c| {
            Dialog::new("t.panel_fold_size", SAMPLE, DialogSize::Tool).open(&mut open).show(c, |ui| {
                ui.label("body text of the window");
                ui.allocate_space(egui::vec2(10.0, 220.0));
            });
        })
    };
    let mut p = frame(vec![], &mut th);
    for _ in 0..3 {
        p = frame(vec![], &mut th);
    }
    let size = |p: &Probe| p.inner.expect("window rect").size();
    let before = size(&p);
    let at = |p: &Probe, name: String| p.controls.iter().find(|c| c.label == name).unwrap().rect.center();
    frame(click(at(&p, format!("Collapse {SAMPLE}"))), &mut th);
    for _ in 0..3 {
        p = frame(vec![], &mut th);
    }
    assert!(size(&p).y < before.y - 100.0, "the window did not shrink to its header: {:?}", size(&p));
    frame(click(at(&p, format!("Expand {SAMPLE}"))), &mut th);
    for _ in 0..4 {
        p = frame(vec![], &mut th);
    }
    let after = size(&p);
    assert!(
        (after.x - before.x).abs() <= 1.0 && (after.y - before.y).abs() <= 1.0,
        "size {before:?} before the fold, {after:?} after it"
    );
}

/// A new profile on a 1440 wide window meets the browser as a strip: it has a name for screen
/// readers and opens by a click as well as by Tab and Enter.
#[test]
fn a_new_profile_opens_the_browser_strip_by_mouse_and_keyboard() {
    let mut bad: Vec<String> = vec![];
    for lang in LANGS {
        for by_key in [false, true] {
            crate::set_ui_lang(lang);
            let mut a = app_in(lang);
            a.prefs.browser_open = true;
            let d = panel_fold::def("browser").unwrap();
            let (ctx, mut th) = driven_ctx();
            let p = settle(&mut a, &ctx, &mut th);
            let chev = panel_fold::text(&a.sh.cat, d, false, None).unwrap().name;
            let name = a.sh.cat.t(d.name_key);
            // the browser opened over the canvas is a window, whose chevron takes its words from
            // the shared lookup; in a test build that one is not switched by the catalog
            let over = panel_fold::text_with(&|k, a| crate::tr(k, a), d, false, Some(&name)).unwrap().name;
            let opened = |p: &Probe| has_button(p, &chev) || has_button(p, &over);
            // the strip is the narrow one: a command button may carry the same name
            let strip = p.controls.iter().find(|c| c.role == Role::Button && c.label == name && c.rect.width() <= crate::shell::fold::RAIL_W + 0.5);
            let Some(at) = strip.map(|c| c.rect.center()) else {
                bad.push(format!("{lang:?}: no strip named {name:?}"));
                continue;
            };
            if opened(&p) {
                bad.push(format!("{lang:?}: the browser is open before it was asked for"));
            }
            if !by_key {
                let id = egui::Id::new("ddc.panel_fold.probe");
                pass_on(&ctx, &mut th, id, (1440.0, 900.0), click(at), &mut |c| a.ui(c, None));
            } else if tab_to(&mut a, &ctx, &mut th, &[name.as_str()]) {
                press(&mut a, &ctx, &mut th, egui::Key::Enter);
            } else {
                bad.push(format!("{lang:?}: Tab never reaches the strip {name:?}"));
                continue;
            }
            if !opened(&settle(&mut a, &ctx, &mut th)) {
                let way = if by_key { "Enter" } else { "a click" };
                let seen: Vec<_> = settle(&mut a, &ctx, &mut th)
                    .controls
                    .iter()
                    .filter(|c| c.label.contains(&name))
                    .map(|c| (c.label.clone(), c.rect))
                    .collect();
                bad.push(format!(
                    "{lang:?}: {way} on the strip did not open the browser; strip {at:?}, peek {:?}, named {seen:?}",
                    a.chrome.dock.peeks()
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}
