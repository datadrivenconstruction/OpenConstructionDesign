// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A selection or drawing command that ran and changed nothing says why and what to do. The one
//! place is `EditorApp::run_as`, so every route (ribbon, palette, shortcut, command line) gets it.
use super::EditorApp;
use crate::status::Severity;

/// What a command can change that a person would see: the model, the status line, the toasts,
/// the selection, the running tool, the view and the windows the command may open.
#[derive(PartialEq)]
pub(super) struct Probe {
    pushes: u64,
    seq: u64,
    status: Option<String>,
    toasts: usize,
    selection: u64,
    /// The Reinforcement host pick and form: a pick waiting for hosts is an effect.
    rebar: (bool, bool),
    step: Option<(String, String)>,
    command: Option<&'static str>,
    armed: (bool, bool),
    view: (bool, bool, String),
    /// What hide, isolate and reveal change: it is in no other field.
    hidden: crate::isolate::VisKey,
    windows: [bool; 6],
    dirty: bool,
}

fn selection_hash(sel: &[crate::editor::Sel]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sel.hash(&mut h);
    h.finish()
}

pub(super) fn probe(a: &EditorApp) -> Probe {
    Probe {
        pushes: a.ed.pushes,
        seq: a.ed.status_seq,
        status: a.ed.status.clone(),
        toasts: a.sh.toasts.history.len(),
        selection: selection_hash(&a.ed.selection),
        rebar: crate::rebar_ui::activity(),
        step: a.step_hint(),
        command: a.active_command(),
        armed: (a.ed.tool_armed(), a.ed.opening_mode),
        view: (a.view3d, a.section.is_some(), a.layout.to_string()),
        hidden: a.plan.b.vis.key(),
        windows: [
            crate::ui_kit::modal_up(),
            a.settings_open,
            a.import_open,
            a.autosave_open,
            a.warnings_open,
            a.sh.palette.open,
        ],
        dirty: a.ed.is_dirty(),
    }
}

impl EditorApp {
    /// Commands that act on a selection or start a drawing or modify tool; toggles, dialogs, file
    /// and view commands are not watched (their effect is not in the probe).
    pub(super) fn watched(&self, id: &str) -> bool {
        if ["view.", "file.", "app.", "ai.", "mgr.", "ui."].iter().any(|p| id.starts_with(p)) {
            return false;
        }
        let id = self.sh.reg.resolve(id);
        self.sh.reg.get(id).is_some_and(|c| c.repeatable || !c.context.is_empty())
    }

    /// Key and arguments of the reason `id` did nothing now.
    fn no_effect_reason(&self, id: &str) -> (&'static str, Vec<(&'static str, String)>) {
        let name = ("name", self.label(id));
        // it works on what is hidden, not on the selection
        if self.sh.reg.resolve(id) == "mod.reveal" {
            return ("cmd_noeffect.hidden", vec![name]);
        }
        let ctx = self.sh.reg.get(self.sh.reg.resolve(id)).map(|c| c.context.clone()).unwrap_or_default();
        if !ctx.is_empty() {
            match self.selection_category() {
                None => return ("cmd_noeffect.select", vec![name]),
                Some((cat, what)) => {
                    let fits = ctx.iter().any(|k| k == "*" || *k == cat)
                        && !ctx.iter().any(|k| k.strip_prefix('!') == Some(cat.as_str()));
                    if !fits {
                        return ("cmd_noeffect.type", vec![name, ("what", what)]);
                    }
                }
            }
        }
        if self.ed.levels().is_empty() {
            return ("cmd_noeffect.level", vec![name]);
        }
        ("cmd_noeffect.none", vec![name])
    }

    /// After `id` ran: when it succeeded and nothing a person could see changed, say why.
    pub(super) fn explain_no_effect(&mut self, id: &str, before: Option<&Probe>, was_active: bool) {
        if was_active || before.is_none_or(|b| *b != probe(self)) {
            return;
        }
        let (key, args) = self.no_effect_reason(id);
        let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let msg = self.sh.cat.tf(key, &args);
        self.ed.say(Severity::Refusal, msg);
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::Sel;
    use crate::status::Severity;
    use ddc_ui::i18n::Lang;

    fn app() -> crate::shell::EditorApp {
        crate::file_pick::script_picks(vec![]);
        crate::layout_contract::app_in(Lang::En)
    }

    fn room(a: &mut crate::shell::EditorApp) -> i64 {
        crate::modify_tools::tests::walls(&mut a.ed, &[((0.0, 0.0), (4.0, 0.0))]);
        a.ed.walls[0].id
    }

    /// A selection command with nothing selected that does nothing says so and what to do.
    #[test]
    fn nothing_selected_is_said() {
        let mut a = app();
        let seq = a.ed.status_seq;
        assert!(a.run_as("mod.join", |_| true));
        assert!(a.ed.status_seq > seq, "the silent command left no toast");
        let s = a.ed.status.clone().unwrap_or_default();
        assert!(!s.contains("cmd_noeffect"), "raw key: {s}");
        assert!(s.to_lowercase().contains("select"), "no hint what to do: {s}");
        assert_eq!(a.ed.status_severity(), Some(Severity::Refusal));
    }

    /// A command for another element type names the selection and does not run silently.
    #[test]
    fn wrong_element_type_is_said() {
        let mut a = app();
        let w = room(&mut a);
        a.ed.selection = vec![Sel::Wall(w)];
        let seq = a.ed.status_seq;
        assert!(a.run_as("edit.flip_hand", |_| true));
        assert!(a.ed.status_seq > seq, "the silent command left no toast");
        let s = a.ed.status.clone().unwrap_or_default();
        assert!(!s.contains("cmd_noeffect"), "raw key: {s}");
        assert!(s.contains(&a.sh.cat.t("selcat.wall")), "does not name the selected type: {s}");
    }

    /// A command that did something stays quiet, and so does one that is already running.
    #[test]
    fn a_command_with_an_effect_adds_no_reason() {
        let mut a = app();
        let w = room(&mut a);
        a.ed.selection = vec![Sel::Wall(w)];
        let seq = a.ed.status_seq;
        assert!(a.run("mod.move"));
        assert_eq!(a.ed.status_seq, seq, "{:?}", a.ed.status);
        assert!(a.run("mod.move"), "a second press is no reason either");
        assert_eq!(a.ed.status_seq, seq, "{:?}", a.ed.status);
    }

    /// Reveal after hide and isolate changes the view: no refusal. With nothing hidden it says
    /// that, and never asks for a selection.
    #[test]
    fn reveal_speaks_of_hidden_elements_not_of_the_selection() {
        let mut a = app();
        let w = room(&mut a);
        for hide in ["mod.hide", "mod.isolate"] {
            a.ed.selection = vec![Sel::Wall(w)];
            let seq = a.ed.status_seq;
            assert!(a.run(hide));
            assert!(a.plan.b.vis.temp_on(), "{hide} hides nothing");
            a.ed.selection.clear();
            assert!(a.run("mod.reveal"));
            assert!(!a.plan.b.vis.temp_on());
            assert_eq!(a.ed.status_seq, seq, "{hide}, then reveal: {:?}", a.ed.status);
        }
        assert!(a.run("mod.reveal"));
        let want = a.sh.cat.tf("cmd_noeffect.hidden", &[("name", a.label("mod.reveal").as_str())]);
        assert_eq!(a.ed.status.as_deref(), Some(want.as_str()));
    }

    /// Every watched command, with and without a selection, either did something or said why.
    #[test]
    fn no_command_is_silent() {
        let reg = ddc_ui::commands::Registry::builtin();
        let mut silent = vec![];
        let mut runs = 0;
        for c in reg.all() {
            let id = c.id.as_str();
            if c.alias.is_some() || !["arch.", "str.", "mod.", "mep.", "ann."].iter().any(|p| id.starts_with(p)) {
                continue;
            }
            for sel in [false, true] {
                let mut a = app();
                if sel {
                    let w = room(&mut a);
                    a.ed.selection = vec![Sel::Wall(w)];
                }
                if !a.watched(id) {
                    continue;
                }
                let before = super::probe(&a);
                let was = a.active_command() == Some(reg.resolve(id));
                if !a.run(id) || was {
                    continue;
                }
                runs += 1;
                if before == super::probe(&a) {
                    silent.push(format!("{id} (selection={sel})"));
                }
                if let Some(s) = &a.ed.status {
                    assert!(!s.contains("cmd_noeffect."), "{id}: raw key {s}");
                }
            }
        }
        crate::file_pick::clear_script();
        assert!(runs >= 20, "only {runs} watched commands ran");
        assert!(silent.is_empty(), "{} silent commands:\n{}", silent.len(), silent.join("\n"));
    }
}
