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
        let before = panel_fold::collapsed(&a.prefs, d.id);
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
