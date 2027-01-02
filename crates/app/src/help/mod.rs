// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Help with no external documents: an F1 window with search and a context topic (`panel`), the
//! "First steps" tutorial (`tutorial`), "Open sample" (`sample`), "What's new".
//! Shell hooks: `register` in `shell::REGISTER`, `frame` in `EditorApp::ui`.
pub mod first_card;
pub mod first_project;
#[cfg(test)]
mod guide_tests;
pub mod panel;
pub mod refdock;
pub mod sample;
pub mod tutorial;
pub mod ui_tour;

use crate::shell::EditorApp;
use crate::ui_kit as kit;
use ddc_ui::help::{self as h, Library};
use ddc_ui::notify::Level;
use ddc_ui::Lang;
use std::cell::RefCell;

#[derive(Default)]
struct State {
    panel: panel::Panel,
    tour: tutorial::Tour,
    first: first_project::First,
    news: bool,
    lib: Option<Library>,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|s| f(&mut s.borrow_mut()))
}

/// A guide or "What's new" is on screen.
pub(crate) fn guiding() -> bool {
    with(|s| s.tour.open || s.first.open || s.news)
}

/// The "Your first house" guide: a house with the editor's own tools, no AI model needed.
pub fn first_house() {
    with(|s| s.tour.open_house());
}

/// The short first project of the start screen, from its first step.
pub fn first_project() {
    with(|s| {
        s.tour.open = false;
        s.first.start();
    });
}

#[cfg(test)]
fn first_state() -> (bool, usize) {
    with(|s| (s.first.open, s.first.step))
}

/// The help window on one topic.
pub fn open_topic(id: &str) {
    with(|s| {
        s.panel.open = true;
        s.panel.show_topic(id);
    })
}

/// The tutorial card: open, lesson or guide, step, finished.
#[cfg(test)]
fn tour_state() -> (bool, usize, usize, bool) {
    with(|s| (s.tour.open, s.tour.lesson, s.tour.step, s.tour.finished()))
}

/// Open the help window with the search box filled.
pub fn search(q: &str) {
    with(|s| {
        s.panel.open = true;
        s.panel.query = q.to_string();
        s.panel.focus_search();
    })
}

pub fn register(app: &mut EditorApp) {
    app.register_command("app.help", |_| {
        with(|s| {
            s.panel.open = true;
            s.panel.want_context = true;
        })
    });
    app.register_command("help.tutorial", |_| with(|s| s.tour.open()));
    app.register_command("help.sample", |app| open_sample(app));
    app.register_command("help.whats_new", |_| with(|s| s.news = true));
    app.register_command("help.reference", |_| refdock::toggle());
}

/// Context keys for F1 by importance: the button under the cursor, tool, selection, view, general.
pub fn context_keys(app: &EditorApp, hovered: Option<String>) -> Vec<String> {
    let mut k: Vec<String> = hovered.into_iter().collect();
    if let Some(c) = app.active_command() {
        k.push(c.to_string());
    }
    if let Some((cat, _)) = app.selection_category() {
        k.push(format!("sel:{cat}"));
        if matches!(cat.as_str(), "door" | "window") {
            k.push("sel:opening".into());
        }
    }
    let view = if crate::sheet_view::active().is_some() {
        "view:sheet"
    } else if app.section.is_some() {
        "view:section"
    } else if app.view3d {
        "view:3d"
    } else {
        "view:plan"
    };
    k.push(view.into());
    k.push("app.help".into());
    k
}

/// The ribbon command under the cursor (its button in the previous frame).
fn hovered_command(app: &EditorApp, ctx: &egui::Context) -> Option<String> {
    let p = ctx.pointer_hover_pos()?;
    app.sh
        .reg
        .all()
        .iter()
        .find(|c| ddc_ui::widgets::ribbon::button_rect(ctx, &c.id).is_some_and(|r| r.contains(p)))
        .map(|c| app.sh.reg.resolve(&c.id).to_string())
}

/// The topics are read again at the next frame: a language file of the browser build has arrived.
#[cfg(target_arch = "wasm32")]
pub fn texts_arrived() {
    with(|s| s.lib = None);
}

/// Help, tutorial and sample windows per frame; commands from them run after the frame.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context) {
    first_card::frame(app, ctx);
    let lang = app.sh.cat.lang;
    let mut st = ST.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if !matches!(&st.lib, Some(l) if l.lang == lang) {
        st.lib = Some(Library::builtin(lang));
    }
    let mut acts: Vec<panel::Act> = vec![];
    // F1 during a tool: the keys of its current step, from the hint table
    let mut tool_topic = None;
    if st.panel.want_context {
        if let (Some(t), Some(lib)) = (crate::interact::hints::help_topic(&app.ed), st.lib.as_mut()) {
            lib.topics.retain(|x| x.id != t.id);
            tool_topic = Some(t.id.clone());
            lib.topics.push(t);
        }
    }
    // a `?` button asked for the topic of its panel or field
    if let (Some(k), Some(lib)) = (ddc_ui::help_ctx::take_request(ctx), &st.lib) {
        if let Some(id) = lib.for_keys([k.as_str(), "app.help"]).map(|t| t.id.clone()) {
            st.panel.show_topic(&id);
        }
        st.panel.query.clear();
    }
    if let Some(lib) = &st.lib {
        if std::mem::take(&mut st.panel.want_context) {
            let hovered = hovered_command(app, ctx);
            let at = usize::from(hovered.is_some());
            let mut keys = context_keys(app, hovered);
            // a field under the pointer or with the keyboard focus beats the tool; the panel
            // under the pointer comes after the tool and the selection (their topics are closer),
            // before the view and the general topic that end the list
            let end = keys.len().saturating_sub(2);
            drop(keys.splice(end..end, ddc_ui::help_ctx::region_keys(ctx)));
            drop(keys.splice(at..at, ddc_ui::help_ctx::field_keys(ctx)));
            let id = tool_topic
                .or_else(|| lib.for_keys(keys.iter().map(String::as_str)).map(|t| t.id.clone()));
            if let Some(id) = id {
                st.panel.show_topic(&id);
            }
            st.panel.query.clear();
            st.panel.focus_search();
        }
        panel::show(ctx, &mut st.panel, lib, &app.sh.cat, &app.sh.reg, &mut acts);
    }
    if st.first.open {
        let n = st.tour.snap(&app.ed.model, app.ed.revision, app.ed.level);
        let now = tutorial::Snap { n, view3d: app.view3d, ..tutorial::Snap::default() };
        st.first.tick(&now);
        if let first_project::Out::Run(id) = first_project::show(ctx, &mut st.first, &app.sh.cat, &app.sh.theme) {
            acts.push(panel::Act::Run(id.to_string()));
        }
    }
    if st.tour.open {
        let n = st.tour.snap(&app.ed.model, app.ed.revision, app.ed.level);
        let now = tutorial::Snap {
            n,
            view3d: app.view3d,
            active: app.active_command().map(String::from),
            sel: app.selection_category().map(|c| c.0),
            palette: app.sh.palette.open,
            xlsx: tutorial::xlsx_counts(),
            files: tutorial::file_counts(),
        };
        st.tour.resume(&now);
        st.tour.tick(&now);
        if std::mem::take(&mut st.tour.entered) {
            let tab = st
                .tour
                .current()
                .and_then(|s| s.cmd)
                .and_then(|id| app.sh.reg.get(id))
                .and_then(|c| c.tab.clone());
            if let Some(tab) = tab {
                let known = app.sh.reg.tabs();
                app.sh.ribbon.set_tab(&tab, &known);
            }
        }
        if let tutorial::Out::Run(id) = tutorial::show(ctx, &mut st.tour, &app.sh.cat, &app.sh.reg)
        {
            acts.push(panel::Act::Run(id));
        }
    }
    if st.news {
        news(ctx, &mut st.news, lang, app, &mut acts);
    }
    let busy = st.tour.open || st.first.open || st.panel.open || st.news;
    ST.with(|s| *s.borrow_mut() = st);
    ui_tour::frame(app, ctx, busy);
    for a in acts {
        match a {
            panel::Act::Run(id) => {
                app.run(&id);
            }
            panel::Act::Open(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
        }
    }
}

pub(crate) fn news(
    ctx: &egui::Context,
    open: &mut bool,
    lang: Lang,
    app: &EditorApp,
    acts: &mut Vec<panel::Act>,
) {
    let t = h::whats_new(lang);
    let lib = Library::from_files(lang, &[]);
    let c = &app.sh.cat;
    let mut closed = false;
    kit::Dialog::new(
        "help_news",
        c.t("cmd.help.whats_new"),
        kit::DialogSize::Tool,
    )
    .stable()
    .open(open)
    .show(ctx, |ui| {
        kit::pinned_footer(ui, |ui, footer| {
            if footer {
                closed |= kit::cancel_button(ui, c.t("dlg.close")).clicked();
            } else {
                panel::body(ui, &t, &lib, c, &app.sh.reg, acts);
            }
        });
    });
    if closed {
        *open = false;
    }
}

/// Replace the model with the sample, after asking about unsaved edits; refuses while a save or
/// open is busy. "Something to lose" is decided by the journal (`Editor::is_dirty`): it sees every table.
pub fn open_sample(app: &mut EditorApp) {
    crate::project_ui::request_sample(app);
}

/// The replacement itself: only from `project_ui` (the question is already asked). Lowest-level plan, view fit to size.
pub(crate) fn load_sample(app: &mut EditorApp) {
    let r = sample::build_in(app.sh.cat.lang).and_then(|m| {
        let level = sample::first_level(&m);
        app.ed.adopt_untitled(m, level)
    });
    match r {
        Ok(()) => {
            crate::project_ui::after_swap(app);
            app.quick.star.sample = Some(app.ed.project_id());
            first_card::offer(app);
            let msg = app.sh.cat.t("help.sample.opened");
            app.sh.toasts.push(Level::Info, msg, None);
        }
        Err(e) => {
            let e = e.to_string();
            let msg = app.sh.cat.tf("help.sample.failed", &[("e", e.as_str())]);
            app.sh.toasts.push(Level::Warning, msg, None);
        }
    }
}

/// Asks for a file to save with `ext`; the extension is added when the name lacks it.
fn ask_save(title: String, name: String, filter: &str, ext: &str) -> Option<std::path::PathBuf> {
    crate::file_pick::save_checked(&name, &[ext], |at| {
        let at = std::path::Path::new(at);
        let mut d = crate::file_pick::Dlg::new().add_filter(filter, &[ext]).set_title(title.clone());
        if let Some(dir) = at.parent().filter(|d| d.is_dir()) {
            d = d.set_directory(dir);
        }
        if let Some(n) = at.file_name() {
            d = d.set_file_name(n.to_string_lossy());
        }
        d.save_file()
    })
}

fn saved_toast(app: &mut EditorApp, r: Result<std::path::PathBuf, String>) {
    match r {
        Ok(p) => {
            let file = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            let msg = app.sh.cat.tf("first_card.card.saved", &[("file", file.as_str())]);
            app.sh.toasts.push(Level::Info, msg, None);
        }
        Err(e) => {
            let msg = app.sh.cat.tf("first_card.card.failed", &[("e", e.as_str())]);
            app.sh.toasts.push(Level::Warning, msg, None);
        }
    }
}

/// The first card's "Sheet as PDF": asks where, then writes sheet 1 ([`sample::first_sheet_pdf`]).
pub(crate) fn save_sheet_pdf(app: &mut EditorApp) {
    let number = app.ed.model.sheets().ok().and_then(|s| s.first().map(|s| s.1.number.clone()));
    let name = format!("{}.pdf", number.unwrap_or_else(|| "sheet".into()));
    let Some(path) = ask_save(app.sh.cat.t("first_card.card.pdf"), name, "PDF", "pdf") else {
        return;
    };
    let r = sample::first_sheet_pdf(&app.ed, &path).map(|_| path);
    saved_toast(app, r);
}

/// The first card's "Estimate as XLSX": asks where, then writes the estimate workbook
/// ([`sample::estimate_xlsx`]).
pub(crate) fn save_estimate_xlsx(app: &mut EditorApp) {
    let name = format!("{}.xlsx", app.sh.cat.t("first_card.card.estimate_file"));
    let Some(path) = ask_save(app.sh.cat.t("first_card.card.estimate"), name, "XLSX", "xlsx") else {
        return;
    };
    let r = sample::estimate_xlsx(&app.ed.model, &path).map(|_| path);
    saved_toast(app, r);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::{Catalog, Registry};

    #[test]
    fn help_commands_and_strings_exist() {
        let reg = Registry::builtin();
        for id in ["app.help", "help.tutorial", "help.sample", "help.whats_new"] {
            assert!(reg.get(id).is_some(), "{id}");
        }
        for lang in [Lang::Ru, Lang::En] {
            let c = Catalog::new(lang);
            for k in [
                "help.title",
                "help.search",
                "help.back",
                "help.empty",
                "help.commands",
                "help.see",
                "help.sec.steps",
                "help.sec.keys",
                "help.sec.tips",
                "help.cancel",
                "help.sample.replace",
                "help.sample.open",
                "help.sample.opened",
                "help.sample.failed",
                "cmd.help.tutorial",
                "cmd.help.sample",
                "cmd.help.whats_new",
            ] {
                assert_ne!(c.t_in(lang, k), k, "{lang:?} {k}");
            }
        }
    }

    /// Commands a sentence of the help calls missing: links, keys and ids in it; an intro
    /// paragraph that names none speaks of the whole topic.
    fn denied(reg: &Registry, t: &h::Topic, spans: &[h::Inline], intro: bool) -> Vec<String> {
        let mut ids = vec![];
        for s in spans {
            match s {
                h::Inline::Cmd(id) => ids.push(id.clone()),
                h::Inline::Key(k) => ids.extend(
                    reg.all()
                        .iter()
                        .filter(|c| {
                            c.id == *k
                                || c.mnemonic.as_deref() == Some(k.as_str())
                                || c.shortcuts.contains(k)
                        })
                        .map(|c| c.id.clone()),
                ),
                _ => {}
            }
        }
        if ids.is_empty() && intro {
            ids = t.commands.clone();
        }
        ids
    }

    /// Denials of the English help that name a command the menus run.
    fn false_denials(a: &EditorApp, topics: &[h::Topic]) -> Vec<String> {
        const DENIALS: [&str; 5] =
            ["not available", "not wired", "planned", "not implemented", "are inactive"];
        let mut bad = vec![];
        for t in topics {
            for b in &t.blocks {
                let (spans, intro) = match b {
                    h::Block::Para(s) => (s, true),
                    h::Block::Step(_, s) | h::Block::Bullet(s) => (s, false),
                    h::Block::Heading(_) => continue,
                };
                let text: String = spans
                    .iter()
                    .map(|s| match s {
                        h::Inline::Text(x) | h::Inline::Bold(x) => x.to_lowercase(),
                        _ => String::new(),
                    })
                    .collect();
                if !DENIALS.iter().any(|d| text.contains(d)) {
                    continue;
                }
                for id in denied(&a.sh.reg, t, spans, intro) {
                    if a.sh.ribbon.enabled(&a.sh.reg, &id) {
                        bad.push(format!("{}: {id}", t.id));
                    }
                }
            }
        }
        bad
    }

    /// The help must not call a command missing that runs.
    #[test]
    fn help_denies_no_command_that_runs() {
        let a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "t".into());
        let lib = Library::builtin(Lang::En);
        assert!(lib.topics.len() >= 40);
        assert_eq!(false_denials(&a, &lib.topics), Vec::<String>::new());
    }

    /// The check above sees each way a topic can deny a command, and keeps true ones.
    #[test]
    fn false_denials_are_found() {
        let a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "t".into());
        let of = |body: &str| {
            let src = format!("# T
@commands file.save

{body}
");
            false_denials(&a, &[h::parse("t", &src).unwrap()])
        };
        let hit = vec!["t: file.save".to_string()];
        assert_eq!(of("**Status: planned.** Saving."), hit);
        assert_eq!(of("**Not available yet:** saving (`Ctrl+S`)."), hit);
        assert_eq!(of("Intro.

## steps
1. Saving ([[cmd:file.save]]) is planned."), hit);
        assert!(of("Intro.

## steps
1. Calibrating is not available.").is_empty());
        assert!(of("Save with `Ctrl+S`.").is_empty());
    }

    #[test]
    fn f1_topic_follows_tool_selection_and_view() {
        let lib = Library::builtin(Lang::Ru);
        let pick = |keys: &[&str]| lib.for_keys(keys.iter().copied()).map(|t| t.id.clone());
        assert_eq!(
            pick(&["arch.wall", "view:plan", "app.help"]).as_deref(),
            Some("walls")
        );
        assert_eq!(
            pick(&["sel:opening", "view:plan"]).as_deref(),
            Some("doors_windows")
        );
        assert_eq!(pick(&["view:3d", "app.help"]).as_deref(), Some("views_3d"));
        assert_eq!(pick(&["nope", "app.help"]).as_deref(), Some("interface"));
        // every wired command with a ribbon tab finds a topic via @context or a mention
        let reg = Registry::builtin();
        let missing: Vec<&str> = crate::shell::WIRED
            .iter()
            .copied()
            .filter(|id| reg.get(id).is_some_and(|c| c.tab.is_some()))
            .filter(|id| lib.for_context(id).is_none() && lib.mentioning(id).is_empty())
            .collect();
        assert!(missing.is_empty(), "missing help: {missing:?}");
    }

    #[test]
    fn a_dot_in_a_typed_file_name_is_part_of_the_name() {
        crate::web_files::play(true);
        let card = ask_save("t".into(), "Card 2.1".into(), "PDF", "pdf");
        let table = crate::schedule::ui::save_dialog("Doors 2.1");
        crate::web_files::play(false);
        let name = |p: Option<std::path::PathBuf>| p.unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(card), "Card 2.1.pdf");
        assert_eq!(name(table), "Doors 2.1.xlsx");
    }

    #[test]
    fn a_file_that_has_the_appended_name_is_asked_about() {
        let d = std::env::temp_dir().join(format!("ddc-card-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let there = d.join("Card 2.1.pdf");
        std::fs::write(&there, b"x").unwrap();
        let asked = std::cell::RefCell::new(vec![]);
        let typed = d.join("Card 2.1");
        let got = crate::file_pick::save_checked("Card", &["pdf"], |at| {
            asked.borrow_mut().push(at.to_string());
            Some(if at == "Card" { typed.clone() } else { at.into() })
        });
        assert_eq!(got.as_ref(), Some(&there));
        assert_eq!(*asked.borrow(), ["Card".to_string(), there.to_string_lossy().into_owned()]);
        let _ = std::fs::remove_dir_all(d);
    }
}
