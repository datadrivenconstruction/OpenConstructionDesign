// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A file locked by another computer: its name, and "Take over" behind a second question. The
//! system cannot tell from here whether that computer still works, so only the person decides.

use std::path::{Path, PathBuf};

use ddc_model::{LockHolder, ProjectLock};
use egui::{self, RichText};

use super::save_fail::Again;
use super::{file_name, h_save_copy, right_to_left, shared, start_open, start_save, Notice, Pending};
use crate::shell::EditorApp;
use crate::ui_kit as kit;

pub(super) struct OtherComputer {
    path: PathBuf,
    holder: LockHolder,
    may_take: bool,
    /// The save that met the lock; `None`: an open.
    again: Option<Again>,
    /// That save was the last step of closing the window.
    closing: bool,
    /// The second question is up.
    sure: bool,
}

/// The message for a busy `path`, when another computer holds it.
pub(super) fn notice(a: &EditorApp, path: &Path, again: Option<Again>) -> Option<Notice> {
    let holder = ProjectLock::other_computer(path)?;
    Some(Notice::OtherComputer(OtherComputer {
        path: path.to_path_buf(),
        holder,
        may_take: ProjectLock::may_take_over(path),
        again,
        closing: matches!(a.project_ui.after_save, Some(Pending::Close)),
        sure: false,
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    ReadOnly,
    OwnCopy,
    /// Asks the second question.
    Ask,
    TakeOver,
    Close,
}

pub(super) fn window(a: &mut EditorApp, ctx: &egui::Context, o: OtherComputer) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let (name, who) = (file_name(&o.path), o.holder.who());
    let args = [("name", name.as_str()), ("host", who.as_str())];
    let mut act = None;
    let own_copy = !o.sure && o.again.is_none() && !shared::bringing(a);
    let key = if o.sure { "project.take_over" } else { "project.locked_other" };
    let m = kit::modal_dialog(key, ctx, |ui| {
        ui.set_width(ddc_ui::theme::layout::DIALOG_FORM);
        let (title, body) = match (o.sure, &o.again) {
            (true, _) => ("project.take_over.title", "project.take_over.body"),
            (false, None) => ("project.locked.title", "project.locked_other.body"),
            (false, Some(_)) => ("project.locked.title", "project.locked_other.save"),
        };
        kit::modal_title(ui, c.t(title));
        let mut text = c.tf(body, &args);
        if o.may_take && !o.sure {
            text = format!("{text}\n\n{}", c.t("project.locked_other.hint"));
        }
        ui.label(RichText::new(text).color(th.c("text.secondary")));
        ui.add_space(ddc_ui::theme::space::SM);
        if own_copy && shared::offer(ui, c, th) {
            act = Some(Act::OwnCopy);
        }
        right_to_left(ui, |ui| {
            if o.sure {
                if kit::confirm_danger_button(ui, c.t("project.btn.take_over"), true).clicked() {
                    act = Some(Act::TakeOver);
                }
            } else if o.again.is_none() && kit::primary_action(ui, c.t("project.btn.read_only"), None) {
                act = Some(Act::ReadOnly);
            }
            if kit::cancel_button(ui, c.t("project.btn.cancel")).clicked() {
                act = Some(Act::Close);
            }
            if o.may_take && !o.sure && kit::secondary_button(ui, c.t("project.btn.take_over")).clicked() {
                act = Some(Act::Ask);
            }
        });
    });
    if act.is_none() && m.should_close() {
        act = Some(Act::Close);
    }
    match act {
        None => a.project_ui.notice = Some(Notice::OtherComputer(o)),
        Some(act) => run(a, act, o),
    }
}

pub(super) fn run(a: &mut EditorApp, act: Act, mut o: OtherComputer) {
    match act {
        Act::Close => a.project_ui.then = None,
        Act::ReadOnly => start_open(a, o.path, true),
        Act::OwnCopy => shared::ask_copy(a, o.path),
        Act::Ask => {
            o.sure = true;
            a.project_ui.notice = Some(Notice::OtherComputer(o));
        }
        Act::TakeOver => {
            // the open or the save below takes its own lock
            if ProjectLock::take_over(&o.path, &o.holder).map(drop).is_err() {
                let name = file_name(&o.path);
                let title = a.sh.cat.t("project.locked.title");
                let body = a.sh.cat.tf("project.take_over.failed", &[("name", name.as_str())]);
                a.project_ui.notice = Some(Notice::Plain { title, body });
                a.project_ui.then = None;
                return;
            }
            match o.again {
                None => start_open(a, o.path, false),
                Some(Again::Copy) => h_save_copy(a),
                Some(Again::Save(_)) => {
                    if o.closing {
                        a.project_ui.after_save = Some(Pending::Close);
                    }
                    if !start_save(a, Some(o.path)) {
                        a.project_ui.after_save = None;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, wait_for_job};
    use super::*;

    fn far_lock(p: &Path) {
        for (tail, text) in [
            (".lock", "999999"),
            (".lock.pid", "999999"),
            (".lock.host", "999999\nFAR-AWAY\nmark"),
        ] {
            std::fs::write(format!("{}{tail}", p.display()), text).unwrap();
        }
    }

    fn take(a: &mut EditorApp) -> OtherComputer {
        match a.project_ui.notice.take() {
            Some(Notice::OtherComputer(o)) => o,
            _ => panic!("the message with the computer's name"),
        }
    }

    /// Opening and saving name the computer, change nothing, and go on only after both answers.
    #[test]
    fn a_file_of_another_computer_is_taken_over_only_when_told_twice() {
        let (mut a, d) = app("otherpc");
        let p = d.join("house.ddc");
        crate::editor::Editor::new_in_memory().unwrap().save_project_as(&p).unwrap();
        let before = std::fs::read(&p).unwrap();
        far_lock(&p);
        start_open(&mut a, p.clone(), false);
        let o = take(&mut a);
        assert!(o.holder.host == "FAR-AWAY" && o.may_take && a.project_ui.job.is_none());
        assert!(!start_save(&mut a, Some(p.clone())));
        let o = take(&mut a);
        assert_eq!(std::fs::read(&p).unwrap(), before);
        run(&mut a, Act::Ask, o);
        let o = take(&mut a);
        assert!(o.sure && a.project_ui.job.is_none());
        assert!(ProjectLock::other_computer(&p).is_some(), "still nothing removed");
        run(&mut a, Act::TakeOver, o);
        wait_for_job(&mut a);
        assert_eq!(a.ed.project.path(), Some(p.as_path()));
        assert!(ProjectLock::other_computer(&p).is_none());
        let _ = std::fs::remove_dir_all(d);
    }
}
